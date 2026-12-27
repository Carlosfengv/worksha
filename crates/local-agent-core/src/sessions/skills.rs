//! Join authorized session facts in memory. Only Hermes needs a bounded on-demand read.
mod insights;
mod outcomes;
mod quality;
use crate::plugin::platform::{SkillQualityData, SkillVerdict, SkillVersion, SkillVersionOrigin};

// Only explicit skill metadata qualifies. Agent and package versions have
// different lifecycles and are deliberately excluded.
pub(super) fn recorded_version(input: &serde_json::Value) -> Option<SkillVersion> {
    let label = input["skill_version"]
        .as_str()
        .or_else(|| input["skillVersion"].as_str())?
        .trim();
    if label.is_empty()
        || label.len() > 64
        || !label
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"-._+".contains(&c))
        || sanitize_label(label, 64) != label
    {
        return None;
    }
    Some(SkillVersion {
        label: label.into(),
        origin: SkillVersionOrigin::Recorded,
    })
}
#[cfg(test)]
mod tests;
use super::{CallSummary, NativeResult, NativeSessions, sanitize_label, unique_files};
use crate::plugin::platform::{SKILL_AGENTS, SkillFeedback, SkillSignal};
use crate::{
    plugin::platform::{
        SKILL_PAGE, SkillFile, SkillFilter, SkillInvocation, SkillObservation, SkillResult,
        SkillRow, SkillSource, SkillTotals,
    },
    projects::{hash, writes::FileWrite},
};
use chrono::{DateTime, NaiveDate, Utc};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    path::Path,
    sync::Arc,
};

pub struct SkillQuery<'a> {
    pub filter: &'a SkillFilter,
    pub today: NaiveDate,
    pub offset: usize,
    pub insights: bool,
    pub quality: Option<&'a SkillQualityData>,
    pub feedback: &'a BTreeMap<String, SkillFeedback>,
    pub include_writes: bool,
    pub authorized: &'a BTreeSet<String>,
    pub hidden: &'a [String],
    pub visible: &'a dyn Fn(&Path) -> bool,
}

impl SkillQuery<'_> {
    // The desktop displays timestamps and calendar dates in Asia/Shanghai.
    pub fn day(at: DateTime<Utc>) -> NaiveDate {
        at.with_timezone(&chrono_tz::Asia::Shanghai).date_naive()
    }
}

fn skill_name(call: &CallSummary) -> Option<&str> {
    call.skill.as_ref()?.name.as_deref()
}

#[derive(Clone, Default, serde::Serialize, serde::Deserialize)]
pub(super) struct SkillIndex {
    pub(super) injections: Vec<CallSummary>,
    pub(super) replies: HashMap<String, Reply>,
}
#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub(super) struct Reply {
    pub(super) id: String,
    pub(super) native: String,
    pub(super) at: Stamp,
    pub(super) chars: usize,
}
impl SkillIndex {
    pub(super) fn reply(&mut self, event: &super::Event, chars: usize) {
        if let Some(time) = event.timestamp.as_deref().and_then(|t| t.parse().ok()) {
            self.replies.insert(
                event.turn_id.clone(),
                Reply {
                    id: event.id.clone(),
                    native: event.native_id.clone(),
                    at: (time, event.source_line),
                    chars,
                },
            );
        } else {
            self.replies.remove(&event.turn_id);
        }
    }
}

#[derive(Default)]
pub(super) struct Session {
    pub(super) project: Option<String>,
    pub(super) profile: Option<String>,
    pub(super) calls: Arc<Vec<CallSummary>>,
    pub(super) writes: Vec<FileWrite>,
    pub(super) index: Arc<SkillIndex>,
    deliveries: Vec<super::journal::SessionDelivery>,
}

impl NativeSessions {
    pub fn skill_observation(&self, query: SkillQuery<'_>) -> NativeResult<SkillObservation> {
        let mut profiles = BTreeMap::new();
        let (mut sources, mut sessions, as_of, revision) = {
            let state = self.lock()?;
            let sources: Vec<_> = SKILL_AGENTS
                .into_iter()
                .take(if query.insights { 4 } else { 2 })
                .map(|agent| {
                    let source = state.sources.iter().find(|s| s.agent_id == agent);
                    let readable = query.authorized.contains(agent)
                        && source.is_some_and(|s| s.enabled)
                        && self.source_active(agent);
                    SkillSource {
                        agent: agent.into(),
                        readable,
                        status: source
                            .map(|s| {
                                if !s.enabled {
                                    "disabled".into()
                                } else if readable
                                    && agent == "hermes"
                                    && s.status == "partial"
                                    && s.error.as_deref() == Some(super::hermes::MISSING_DATABASE)
                                    && s.session_count == 0
                                {
                                    "missing".into()
                                } else {
                                    s.status.clone()
                                }
                            })
                            .unwrap_or_else(|| "unavailable".into()),
                    }
                })
                .collect();
            let sessions: Vec<_> = unique_files(&state)
                .into_iter()
                .filter_map(|file| {
                    let s = &file.summary;
                    if (s.skill_calls == 0
                        && s.agent_id != "hermes"
                        && file.skill_index.injections.is_empty()
                        && !file.calls.iter().any(|c| c.skill.is_some()))
                        || !sources.iter().any(|a| a.agent == s.agent_id && a.readable)
                        || query
                            .filter
                            .agent
                            .as_ref()
                            .is_some_and(|a| *a != s.agent_id)
                        || s.project_hidden
                        || s.project_id
                            .as_ref()
                            .is_some_and(|p| query.hidden.contains(p))
                        || s.project_path
                            .as_deref()
                            .is_some_and(|path| !(query.visible)(Path::new(path)))
                    {
                        return None;
                    }
                    if s.agent_id == "hermes" {
                        profiles
                            .entry((file.path.clone(), (file.stamp.2, file.stamp.3)))
                            .or_insert_with(Vec::new)
                            .push(s.clone());
                        return None;
                    }
                    Some(Session {
                        profile: None,
                        index: file.skill_index.clone(),
                        deliveries: if query.insights && query.include_writes {
                            file.deliveries.clone()
                        } else {
                            vec![]
                        },
                        project: s.project_name.clone(),
                        calls: file.calls.clone(),
                        writes: if query.include_writes {
                            file.deliverable_writes.clone()
                        } else {
                            vec![]
                        },
                    })
                })
                .collect();
            (sources, sessions, state.as_of.clone(), state.revision)
        };
        if !profiles.is_empty() {
            let current = || self.source_active("hermes") && self.revision().ok() == Some(revision);
            if !super::hermes::skills::load(
                self.home(),
                profiles,
                query.include_writes,
                &mut sessions,
                &current,
            ) && let Some(source) = sources.iter_mut().find(|s| s.agent == "hermes")
            {
                source.status = "partial".into();
            }
            if !current() {
                return Err(super::NativeError::new("unavailable", "Hermes 来源已变化"));
            }
        }
        Ok(observe(&sessions, sources, as_of, &query))
    }
}

type Stamp = (DateTime<Utc>, usize);

struct Hit<'a> {
    call: &'a CallSummary,
    project: Option<&'a str>,
    profile: Option<&'a str>,
    signal: SkillSignal,
    read: Option<&'a CallSummary>,
    at: Option<DateTime<Utc>>,
    result: SkillResult,
    returned: Option<Stamp>,
    verdict: Option<SkillVerdict>,
}

fn known_turn(call: &CallSummary) -> Option<&str> {
    call.turn_id
        .strip_prefix(&call.session_id)
        .and_then(|id| id.strip_prefix(":turn:"))
        .filter(|id| !id.trim().is_empty() && *id != "unknown")
        .map(|_| call.turn_id.as_str())
}

// A matching write receipt proves a write by its own tool, never causation by a skill.
// A write started before a load must not be credited just because its receipt was late.
struct Write<'a> {
    start: Stamp,
    record: &'a FileWrite,
    shared: bool,
}

#[derive(Default)]
struct Turn<'a> {
    attempts: Vec<outcomes::Attempt<'a>>,
    task: Option<crate::plugin::platform::SkillTask>,
    returns: Vec<Stamp>,
    writes: Vec<Write<'a>>,
    participants: BTreeSet<&'a str>,
    responses: BTreeMap<&'a str, Option<u64>>,
    reply: Option<(&'a Reply, &'a [super::journal::SessionDelivery])>,
}
type Turns<'a> = HashMap<&'a str, Turn<'a>>;

struct Evidence<'a> {
    call: &'a CallSummary,
    signal: SkillSignal,
    read: Option<&'a CallSummary>,
}

// A second read in the same turn cannot prove a second invocation. The digest
// distinguishes two installed copies, even when their display names coincide.
fn evidence(session: &Session, insights: bool) -> Vec<Evidence<'_>> {
    let mut result: Vec<Evidence<'_>> = vec![];
    let mut documents = HashMap::<_, usize>::new();
    for call in session.index.injections.iter().chain(session.calls.iter()) {
        let Some(skill) = call.skill.as_ref() else {
            if call.kind == "skill" {
                result.push(Evidence {
                    call,
                    signal: SkillSignal::Tool,
                    read: None,
                });
            }
            continue;
        };
        let signal = skill.signal;
        if call.agent_id == "codex" {
            if !insights
                || skill.result_line.is_none()
                || (signal == SkillSignal::DocumentRead && call.status != "returned")
            {
                continue;
            }
            if let (Some(turn), Some(doc)) = (known_turn(call), skill.document.as_deref()) {
                if let Some(index) = documents.get(&(turn, doc)) {
                    let first = &mut result[*index];
                    if first.signal == SkillSignal::Injection && signal == SkillSignal::DocumentRead
                    {
                        first.signal = SkillSignal::InjectionAndRead;
                        first.read = Some(call);
                    }
                    continue;
                }
                documents.insert((turn, doc), result.len());
            }
        } else if call.kind != "skill" {
            continue;
        }
        result.push(Evidence {
            call,
            signal,
            read: None,
        });
    }
    result
}

fn observe(
    sessions: &[Session],
    sources: Vec<SkillSource>,
    as_of: String,
    q: &SkillQuery<'_>,
) -> SkillObservation {
    let filter = q.filter;
    let reviews = q.quality.and_then(|data| data.task_feedback.as_ref());
    let quality = q.quality.filter(|_| !filter.tasks);
    let needle = filter
        .query
        .as_deref()
        .unwrap_or_default()
        .trim()
        .to_lowercase();
    let mut hits = vec![];
    let mut turns = Turns::new();
    let mut undated = 0;
    for session in sessions {
        let by_id: HashMap<_, _> = session
            .writes
            .iter()
            .filter(|w| !q.hidden.contains(&w.project_id))
            .map(|w| (w.id.as_str(), w))
            .collect();
        for (key, reply) in &session.index.replies {
            turns.entry(key).or_default().reply = Some((reply, &session.deliveries));
        }
        for call in session.calls.iter() {
            let turn = known_turn(call);
            if q.insights
                && call.kind == "model"
                && let Some(key) = turn
            {
                turns
                    .entry(key)
                    .or_default()
                    .responses
                    .insert(&call.id, call.usage.as_ref().and_then(|u| u.total_tokens));
            }
            if let Some(record) = by_id.get(call.id.as_str())
                && let Some(key) =
                    turn.filter(|t| *t == record.turn_id && call.session_id == record.session_id)
                && let Some(start) = call.timestamp.as_deref().and_then(|s| s.parse().ok())
            {
                turns.entry(key).or_default().writes.push(Write {
                    start: (start, record.source_line),
                    record,
                    shared: false,
                });
            }
        }
        for Evidence { call, signal, read } in evidence(session, q.insights) {
            let turn = known_turn(call);
            let result = match call.status.as_str() {
                _ if call.agent_id == "codex" => SkillResult::Observed,
                "returned" => SkillResult::Returned,
                "error" | "failed" => SkillResult::Error,
                _ => SkillResult::Unknown,
            };
            let at = call
                .timestamp
                .as_deref()
                .and_then(|t| t.parse::<DateTime<Utc>>().ok());
            let returned = call
                .result_at
                .filter(|end| {
                    matches!(result, SkillResult::Returned | SkillResult::Observed)
                        && at.is_some_and(|start| start <= *end)
                })
                // A simultaneous receipt and write are only ordered when the
                // transcript proves the receipt preceded the write request.
                .map(|end| {
                    (
                        end,
                        call.skill
                            .as_ref()
                            .and_then(|s| s.result_line)
                            .unwrap_or(usize::MAX),
                    )
                });
            // Capture the entire authorized turn before applying a skill or result filter.
            if reviews.is_some()
                && let Some(key) = turn
            {
                turns
                    .entry(key)
                    .or_default()
                    .attempts
                    .push(outcomes::Attempt {
                        call,
                        result,
                        at,
                        returned,
                    });
            }
            // Include contributors outside the filter when deciding whether a write is shared.
            if let (Some(key), Some(time)) = (turn, returned) {
                let facts = turns.entry(key).or_default();
                facts.returns.push(time);
                facts
                    .participants
                    .insert(skill_name(call).unwrap_or("名称未知"));
            }
            let name = skill_name(call);
            if filter.result.is_some_and(|s| s != result)
                || filter
                    .skill_id
                    .as_ref()
                    .is_some_and(|id| *id != skill_id(name))
                || (!needle.is_empty()
                    && !name.unwrap_or("名称未知").to_lowercase().contains(&needle))
            {
                continue;
            }
            if at.is_none() && quality.is_none() {
                undated += 1;
            }
            if filter
                .window
                .is_some_and(|window| at.map_or(quality.is_none(), |t| !window.contains(t)))
            {
                continue;
            }
            if let Some(days) = filter.days.filter(|&days| days > 0)
                && at.map_or(quality.is_none(), |t| {
                    let age = (q.today - SkillQuery::day(t)).num_days();
                    !(0..i64::from(days)).contains(&age)
                })
            {
                continue;
            }
            hits.push(Hit {
                verdict: None,
                call,
                project: session.project.as_deref(),
                profile: session.profile.as_deref(),
                signal,
                read,
                at,
                result,
                returned,
            });
        }
    }
    for turn in turns.values_mut() {
        turn.returns.sort_unstable();
        turn.writes.sort_unstable_by_key(|w| w.start);
        for write in &mut turn.writes {
            write.shared = turn
                .returns
                .get(1)
                .is_some_and(|second| *second < write.start);
        }
    }
    if filter.calls {
        hits.sort_unstable_by(|a, b| b.at.cmp(&a.at).then_with(|| a.call.id.cmp(&b.call.id)));
    }
    let mut snapshot = SkillObservation {
        quality_revision: q.quality.map(|data| data.revision.clone()),
        lab: None,
        sources,
        as_of,
        undated,
        totals: SkillTotals::default(),
        total: 0,
        offset: q.offset,
        rows: vec![],
        calls: vec![],
        tasks: vec![],
    };
    if let Some(reviews) = reviews
        && !filter.benchmark
    {
        let keys: HashSet<_> = hits.iter().filter_map(|hit| known_turn(hit.call)).collect();
        for key in keys {
            if let Some(turn) = turns.get_mut(key) {
                turn.task = outcomes::task(key, turn, q, reviews);
            }
        }
    }
    if let Some(data) = quality {
        snapshot.lab = quality::assess(&mut hits, &turns, q, data, &mut snapshot);
    } else if filter.calls && !filter.tasks {
        snapshot.calls = hits
            .iter()
            .skip(q.offset)
            .take(SKILL_PAGE)
            .map(|hit| invocation(hit, &turns, q))
            .collect();
    }
    snapshot.totals = totals(&hits, &turns, q);
    if filter.tasks {
        // A task can span multiple invocation pages. Page only after deduplication.
        let mut seen = HashSet::new();
        let mut tasks: Vec<_> = hits
            .iter()
            .filter_map(|hit| {
                let key = known_turn(hit.call)?;
                if !seen.insert(key) {
                    return None;
                }
                turns.get(key)?.task.as_ref()
            })
            .collect();
        tasks.sort_by(|a, b| {
            b.occurred_at
                .cmp(&a.occurred_at)
                .then(a.target_id.cmp(&b.target_id))
        });
        snapshot.total = tasks.len();
        snapshot.tasks = tasks
            .into_iter()
            .skip(q.offset)
            .take(SKILL_PAGE)
            .cloned()
            .collect();
    } else if filter.calls {
        snapshot.total = hits.len();
    } else {
        let mut groups: BTreeMap<_, Vec<_>> = BTreeMap::new();
        for hit in hits {
            groups.entry(skill_name(hit.call)).or_default().push(hit);
        }
        let mut groups: Vec<_> = groups.into_iter().collect();
        groups.sort_by_key(|(_, rows)| std::cmp::Reverse(rows.len()));
        snapshot.total = groups.len();
        for (name, rows) in groups.into_iter().skip(q.offset).take(SKILL_PAGE) {
            let mut agents = BTreeMap::new();
            for hit in &rows {
                *agents.entry(hit.call.agent_id.clone()).or_default() += 1;
            }
            snapshot.rows.push(SkillRow {
                id: skill_id(name),
                name: name.map(str::to_owned),
                agents,
                totals: totals(&rows, &turns, q),
            });
        }
    }
    snapshot
}

// Only a label is asserted by the native events. This is a cross-source label group,
// not an assertion that the installs or versions are identical.
fn skill_id(name: Option<&str>) -> String {
    name.map_or_else(|| "unknown".into(), hash)
}

// Walk each turn's receipts once per aggregation, even if a skill was retried.
fn associated<'a>(turns: &'a Turns<'_>, key: &str, after: Stamp) -> &'a [Write<'a>] {
    if let Some(turn) = turns.get(key) {
        let first = turn.writes.partition_point(|w| w.start <= after);
        &turn.writes[first..]
    } else {
        &[]
    }
}

fn totals(hits: &[Hit<'_>], turns: &Turns<'_>, q: &SkillQuery<'_>) -> SkillTotals {
    let mut stats = SkillTotals {
        attempts: hits.len(),
        quality: q.quality.map(|_| quality::counts(hits)),
        ..Default::default()
    };
    let mut sessions = HashSet::new();
    let mut unique_turns = HashSet::new();
    let mut earliest = HashMap::<_, Stamp>::new();
    for hit in hits {
        let call = hit.call;
        match hit.result {
            SkillResult::Observed => {}
            SkillResult::Returned => stats.returned += 1,
            SkillResult::Error => stats.errors += 1,
            SkillResult::Unknown => stats.unknown += 1,
        }
        if skill_name(call).is_none() {
            stats.unnamed += 1;
        }
        sessions.insert(&call.session_id);
        if let Some(key) = known_turn(call) {
            unique_turns.insert(key);
            if let Some(at) = hit.returned {
                earliest
                    .entry(key)
                    .and_modify(|first| *first = (*first).min(at))
                    .or_insert(at);
            }
        } else {
            stats.unknown_turns += 1;
        }
    }
    stats.last_at = hits
        .iter()
        .filter_map(|h| h.at)
        .max()
        .map(|at| at.to_rfc3339());
    stats.sessions = sessions.len();
    stats.turns = unique_turns.len();
    if q.insights {
        stats.insights = Some(insights::metrics(hits, turns, &unique_turns, &earliest, q));
    }
    if q.include_writes {
        let mut files = HashSet::new();
        let mut count = 0;
        for (key, after) in earliest {
            for w in associated(turns, key, after) {
                let mut visible = false;
                for file in &w.record.files {
                    if (q.visible)(Path::new(&file.path)) {
                        visible = true;
                        files.insert(&file.path);
                    }
                }
                count += usize::from(visible);
            }
        }
        stats.writes = Some(count);
        stats.files = Some(files.len());
    }
    stats
}

fn invocation(hit: &Hit<'_>, turns: &Turns<'_>, q: &SkillQuery<'_>) -> SkillInvocation {
    let call = hit.call;
    let mut file_events = vec![];
    let mut truncated = false;
    let mut count = None;
    let turn = known_turn(call);
    if q.include_writes
        && let (Some(key), Some(after)) = (turn, hit.returned)
    {
        let mut files = HashSet::new();
        for w in associated(turns, key, after) {
            for file in &w.record.files {
                if !(q.visible)(Path::new(&file.path)) {
                    continue;
                }
                files.insert(&file.path);
                if file_events.len() >= 16 {
                    truncated = true;
                    continue;
                }
                file_events.push(SkillFile {
                    evaluation: q.insights.then(|| insights::file(q, w, &file.path)),
                    write_id: w.record.id.clone(),
                    tool: w.record.tool.clone(),
                    occurred_at: w.record.occurred_at.clone(),
                    operation: file.operation.clone(),
                    path: sanitize_label(&file.path, 2048),
                    shared: w.shared,
                });
            }
        }
        count = Some(files.len());
    }
    SkillInvocation {
        assessment: None,
        details: q
            .insights
            .then(|| insights::details(hit, turn.and_then(|key| turns.get(key)), q)),
        id: call.id.clone(),
        name: skill_name(call).map(str::to_owned),
        agent: call.agent_id.clone(),
        product_id: call.agent_product_id.clone(),
        session_id: call.session_id.clone(),
        session_title: call.session_title.clone(),
        project: hit.project.map(|s| sanitize_label(s, 200)),
        turn_id: turn.map(str::to_owned),
        model: call.model.clone(),
        response_id: hit.read.unwrap_or(call).model_response_id.clone(),
        occurred_at: call.timestamp.clone(),
        result: hit.result,
        duration_ms: call.duration_ms,
        file_count: count,
        file_events,
        truncated,
    }
}
