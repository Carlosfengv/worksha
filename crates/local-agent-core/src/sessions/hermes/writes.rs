//! Read result rows newest first, only on an authorized deliverables query.
//! Keep no transcript body or tool arguments between batches.
use super::{Reader, field, read_timestamp, timestamp, unavailable};
use crate::{
    projects::writes::{FileWrite, explicit_success, proposed_any},
    sessions::{NativeError, NativeResult, SessionSummary},
};
use rusqlite::params;
use serde_json::Value;
use std::{
    collections::{BTreeMap, HashMap},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

type Profile = (PathBuf, (u64, u64));
type Call = (String, String);
const PAGE: usize = 512;
const MAX_ROWS: usize = 50_000;
const MAX_BYTES: usize = 32 * 1024 * 1024;

#[derive(Default)]
pub(in crate::sessions) struct Progress(BTreeMap<PathBuf, Scan>);

#[derive(Default)]
struct Scan {
    signature: String,
    before: Option<i64>,
    receipts: HashMap<Call, (bool, Option<String>)>,
    writes: Vec<FileWrite>,
    damaged: bool,
    done: bool,
}

pub(in crate::sessions) fn collect(
    home: &Path,
    profiles: BTreeMap<Profile, Vec<SessionSummary>>,
    revision: u64,
    progress: &mut Progress,
    output: &mut Vec<FileWrite>,
    current: &dyn Fn() -> bool,
) -> NativeResult<bool> {
    let started = Instant::now();
    let mut complete = true;
    let mut budget = Budget {
        rows: 0,
        bytes: 0,
        started,
    };
    progress
        .0
        .retain(|path, _| profiles.keys().any(|(p, _)| p == path));
    for ((path, identity), sessions) in profiles {
        if !current() {
            return Err(NativeError::new("unauthorized", "Hermes 来源授权已变化"));
        }
        if budget.full() {
            complete = false;
            break;
        }
        let Ok(reader) = Reader::open(home, &path) else {
            complete = false;
            continue;
        };
        if reader.identity != identity
            || !reader.messages.contains("tool_calls")
            || !reader.messages.contains("tool_call_id")
        {
            complete = false;
            continue;
        }
        let targets = sessions
            .iter()
            .map(|s| (s.native_id.as_str(), s))
            .collect::<BTreeMap<_, _>>();
        let ids = serde_json::to_string(&targets.keys().collect::<Vec<_>>())
            .map_err(|_| unavailable())?;
        let signature = crate::projects::hash(&format!(
            "{revision}:{identity:?}:{ids}:{:?}:{:?}",
            super::file_stamp(home, &path)?,
            super::super::stamp(&path.with_file_name("state.db-wal"))
        ));
        let scan = progress.0.entry(path).or_default();
        if scan.signature != signature {
            *scan = Scan {
                signature,
                ..Default::default()
            };
        }
        while !scan.done && !budget.full() {
            if !current() {
                return Err(NativeError::new("unauthorized", "Hermes 来源授权已变化"));
            }
            if scan.page(&reader, &targets, &ids, &mut budget).is_err() {
                complete = false;
                break;
            }
        }
        if reader.check(home).is_err() {
            complete = false;
            continue;
        }
        complete &= scan.done && !scan.damaged;
        output.extend(scan.writes.iter().cloned());
    }
    Ok(complete)
}

struct Budget {
    rows: usize,
    bytes: usize,
    started: Instant,
}
impl Budget {
    fn full(&self) -> bool {
        self.rows >= MAX_ROWS
            || self.bytes >= MAX_BYTES
            || self.started.elapsed() >= Duration::from_secs(3)
    }
}

impl Scan {
    fn page(
        &mut self,
        reader: &Reader,
        targets: &BTreeMap<&str, &SessionSummary>,
        ids: &str,
        budget: &mut Budget,
    ) -> rusqlite::Result<()> {
        let cwd = field(&reader.sessions, "s", "cwd");
        let sql=format!("SELECT m.id,m.session_id,m.role,m.timestamp,substr(m.tool_call_id,1,257),
            substr(CAST(CASE WHEN m.role='tool' THEN m.content ELSE m.tool_calls END AS BLOB),1,131073),
            substr({cwd},1,2049)
            FROM messages m JOIN sessions s ON s.id=m.session_id
            WHERE m.id < ?1 AND m.session_id IN (SELECT value FROM json_each(?2))
            AND {} AND (m.role='tool' OR (m.role='assistant' AND m.tool_calls IS NOT NULL))
            ORDER BY m.id DESC LIMIT ?3",reader.visible());
        let mut query = reader.db.prepare(&sql)?;
        let mut rows = query.query(params![self.before.unwrap_or(i64::MAX), ids, PAGE as i64])?;
        let mut count = 0;
        while let Some(row) = rows.next()? {
            let id = row.get::<_, i64>(0)?;
            self.before = Some(id);
            count += 1;
            budget.rows += 1;
            let result = (|| -> rusqlite::Result<()> {
                let session = row.get::<_, String>(1)?;
                let Some(summary) = targets.get(session.as_str()) else {
                    return Ok(());
                };
                let role = row.get::<_, String>(2)?;
                let time = timestamp(read_timestamp(row, 3)?);
                let bytes = row.get::<_, Vec<u8>>(5)?;
                budget.bytes += bytes.len();
                if bytes.len() > 131072 {
                    self.damaged = true;
                    return Ok(());
                }
                let Ok(raw) = std::str::from_utf8(&bytes) else {
                    self.damaged = true;
                    return Ok(());
                };
                let raw = raw.strip_prefix("\0json:").unwrap_or(raw);
                if role == "tool" {
                    let call = row.get::<_, String>(4)?;
                    if call.is_empty() || call.len() > 256 {
                        self.damaged = true;
                        return Ok(());
                    }
                    let value = serde_json::from_str::<Value>(raw)
                        .unwrap_or_else(|_| Value::String(raw.into()));
                    let ok = explicit_success("write_file", &value, false);
                    self.receipts
                        .entry((session, call))
                        .and_modify(|r| r.0 = false)
                        .or_insert((ok, time));
                    return Ok(());
                }
                let Ok(calls) = serde_json::from_str::<Vec<Value>>(raw) else {
                    self.damaged = true;
                    return Ok(());
                };
                let cwd = row
                    .get::<_, Option<String>>(6)?
                    .filter(|p| p.len() <= 2048 && Path::new(p).is_absolute());
                for call in calls {
                    let Some(cid) = call["id"]
                        .as_str()
                        .filter(|id| !id.is_empty() && id.len() <= 256)
                    else {
                        continue;
                    };
                    let Some((true, at)) = self.receipts.remove(&(session.clone(), cid.to_owned()))
                    else {
                        continue;
                    };
                    let Some(tool) = call["function"]["name"].as_str() else {
                        continue;
                    };
                    let files = proposed_any(tool, &call["function"]["arguments"], cwd.as_deref());
                    if files.is_empty() {
                        continue;
                    }
                    self.writes.push(FileWrite {
                        id: format!("{}:hermes-write:{id}:{cid}", summary.id),
                        project_id: summary.project_id.clone().unwrap_or_default(),
                        session_id: summary.id.clone(),
                        agent_id: super::AGENT.into(),
                        agent_product_id: summary.agent_product_id.clone(),
                        turn_id: format!("{}:turn:{id}", summary.id),
                        call_id: cid.into(),
                        tool: tool.into(),
                        occurred_at: at.or_else(|| time.clone()),
                        source_line: usize::try_from(id).unwrap_or_default(),
                        evidence: "同一 Hermes 会话和工具调用的成功回执".into(),
                        files,
                    });
                }
                Ok(())
            })();
            if result.is_err() {
                self.damaged = true;
            }
            if budget.full() {
                return Ok(());
            }
        }
        self.done = count < PAGE;
        if self.done {
            self.receipts.clear();
        }
        Ok(())
    }
}
