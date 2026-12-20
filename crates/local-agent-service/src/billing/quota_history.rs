//! Only sanitized quota windows are retained, with a private identity/credential scope.
use local_agent_core::{billing::AccountSnapshot, providers::files};
use rusqlite::{Connection, OpenFlags, params};
use serde::Serialize;
use std::{
    collections::BTreeMap,
    fs,
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::Path,
    time::Duration,
};

const FILE: &str = "subscription-quota.sqlite3";
const UNAVAILABLE: &str = "额度历史暂不可用";

fn open(directory: &Path, write: bool) -> Result<Option<Connection>, &'static str> {
    let path = directory.join(FILE);
    if write {
        files::private_dir(directory).map_err(|_| UNAVAILABLE)?;
        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)
        {
            Ok(_) => (),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => (),
            Err(_) => return Err(UNAVAILABLE),
        }
    }
    match fs::symlink_metadata(&path) {
        Ok(meta) if meta.is_file() && meta.nlink() == 1 && meta.mode() & 0o777 == 0o600 => (),
        Err(error) if !write && error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        _ => return Err(UNAVAILABLE),
    }
    let mode = if write {
        OpenFlags::SQLITE_OPEN_READ_WRITE
    } else {
        OpenFlags::SQLITE_OPEN_READ_ONLY
    };
    let db = Connection::open_with_flags(&path, mode | OpenFlags::SQLITE_OPEN_NOFOLLOW)
        .map_err(|_| UNAVAILABLE)?;
    db.busy_timeout(Duration::from_millis(400))
        .map_err(|_| UNAVAILABLE)?;
    if write {
        db.execute_batch(
            "PRAGMA journal_mode=WAL;
             CREATE TABLE IF NOT EXISTS subscription_quota_samples(
               account_id TEXT NOT NULL, source_kind TEXT NOT NULL, scope_key TEXT,
               identity_verified INTEGER NOT NULL, window_id TEXT NOT NULL, window_label TEXT NOT NULL,
               resets_at INTEGER, observed_at TEXT NOT NULL, used_percent REAL, remaining_percent REAL, plan TEXT
             );
             CREATE UNIQUE INDEX IF NOT EXISTS subscription_quota_sample_identity ON subscription_quota_samples(
               source_kind,account_id,window_id,observed_at,coalesce(scope_key,''),coalesce(resets_at,0)
             );
             CREATE INDEX IF NOT EXISTS subscription_quota_recent ON subscription_quota_samples(source_kind,account_id,observed_at DESC);"
        ).map_err(|_| UNAVAILABLE)?;
    }
    Ok(Some(db))
}

pub(super) fn record(
    directory: &Path,
    account: &str,
    source: &str,
    credential_scope: Option<&str>,
    snapshot: &AccountSnapshot,
) -> Result<(), &'static str> {
    if snapshot.account_type != "subscription" || snapshot.windows.is_empty() {
        return Ok(());
    }
    let at = chrono::DateTime::parse_from_rfc3339(&snapshot.as_of).map_err(|_| UNAVAILABLE)?;
    let instant = at
        .to_utc()
        .to_rfc3339_opts(chrono::SecondsFormat::Nanos, true);
    let scope = snapshot
        .verified_history_scope
        .as_deref()
        .or(credential_scope);
    let verified = snapshot.verified_history_scope.is_some();
    let mut db = open(directory, true)?.ok_or(UNAVAILABLE)?;
    let tx = db.transaction().map_err(|_| UNAVAILABLE)?;
    for window in &snapshot.windows {
        let reset = window
            .resets_at
            .filter(|reset| *reset > at.timestamp() && *reset < 32_503_680_000);
        let percent = |value: Option<f64>| value.filter(|n| (0.0..=100.0).contains(n));
        let used = percent(window.used_percent);
        let remaining = percent(window.remaining_percent);
        if used.is_none() && remaining.is_none() {
            continue;
        }
        // Claude may invoke its status line several times for a single response.
        // Keep changes and distinct windows, but at most one identical point per minute.
        if source == "claude" {
            let since = at
                .to_utc()
                .checked_sub_signed(chrono::Duration::seconds(60))
                .ok_or(UNAVAILABLE)?
                .to_rfc3339_opts(chrono::SecondsFormat::Nanos, true);
            let duplicate: bool = tx.query_row(
                "SELECT coalesce((SELECT resets_at IS ?4 AND used_percent IS ?5 AND remaining_percent IS ?6 AND observed_at > ?7
                  FROM subscription_quota_samples
                  WHERE account_id=?1 AND source_kind=?2 AND window_id=?3
                  ORDER BY observed_at DESC, rowid DESC LIMIT 1), 0)",
                params![account,source,window.id,reset,used,remaining,since],
                |row| row.get(0),
            ).map_err(|_| UNAVAILABLE)?;
            if duplicate {
                continue;
            }
        }
        tx.execute(
            "INSERT INTO subscription_quota_samples VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11) ON CONFLICT DO NOTHING",
            params![account, source, scope, verified, window.id, window.label, reset, instant, used, remaining, snapshot.plan],
        ).map_err(|_| UNAVAILABLE)?;
    }
    tx.commit().map_err(|_| UNAVAILABLE)
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Sample {
    window_id: String,
    window_label: String,
    resets_at: Option<i64>,
    observed_at: String,
    used_percent: Option<f64>,
    remaining_percent: Option<f64>,
    plan: Option<String>,
    identity_verified: bool,
    scope: &'static str,
    segment: Option<usize>,
}

#[derive(Clone, Serialize)]
pub(super) struct History {
    samples: Vec<Sample>,
    state: &'static str,
}

impl History {
    pub(super) fn read(directory: &Path, account: &str, source: &str) -> Self {
        match read(directory, account, source) {
            Ok(samples) => Self {
                state: if samples.is_empty() { "empty" } else { "ready" },
                samples,
            },
            Err(_) => Self {
                state: "unavailable",
                samples: Vec::new(),
            },
        }
    }
}

fn read(directory: &Path, account: &str, source: &str) -> Result<Vec<Sample>, &'static str> {
    let Some(db) = open(directory, false)? else {
        return Ok(vec![]);
    };
    let mut stmt = db.prepare(
        "SELECT window_id,window_label,resets_at,observed_at,used_percent,remaining_percent,plan,identity_verified,scope_key
         FROM subscription_quota_samples WHERE account_id=?1 AND source_kind=?2
         ORDER BY observed_at DESC, rowid DESC LIMIT 160"
    ).map_err(|_| UNAVAILABLE)?;
    let mut rows = stmt
        .query_map(params![account, source], |row| {
            let verified: bool = row.get(7)?;
            let key: Option<String> = row.get(8)?;
            let scope = match (verified, key.is_some()) {
                (true, true) => "account",
                (false, true) => "credential",
                _ => "source",
            };
            Ok((
                key,
                Sample {
                    window_id: row.get(0)?,
                    window_label: row.get(1)?,
                    resets_at: row.get(2)?,
                    observed_at: row.get(3)?,
                    used_percent: row.get(4)?,
                    remaining_percent: row.get(5)?,
                    plan: row.get(6)?,
                    identity_verified: verified,
                    scope,
                    segment: None,
                },
            ))
        })
        .map_err(|_| UNAVAILABLE)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| UNAVAILABLE)?;
    rows.reverse();
    let mut previous = BTreeMap::<String, (String, i64, usize)>::new();
    let mut next_segment = 0;
    for (key, sample) in &mut rows {
        if let (Some(key), Some(reset)) = (key, sample.resets_at) {
            let segment = previous
                .get(&sample.window_id)
                .filter(|(old_key, old_reset, _)| old_key == key && *old_reset == reset)
                .map(|(_, _, segment)| *segment)
                .unwrap_or_else(|| {
                    next_segment += 1;
                    next_segment
                });
            previous.insert(sample.window_id.clone(), (key.clone(), reset, segment));
            sample.segment = Some(segment);
        } else {
            previous.remove(&sample.window_id);
        }
    }
    Ok(rows.into_iter().map(|(_, sample)| sample).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use local_agent_core::billing::QuotaWindow;

    fn snapshot(second: i64, scope: Option<&str>, resets_at: Option<i64>) -> AccountSnapshot {
        let mut snapshot = AccountSnapshot::new("subscription", "fixture");
        snapshot.verified_history_scope = scope.map(str::to_owned);
        snapshot.as_of = chrono::DateTime::from_timestamp(second, 0)
            .unwrap()
            .to_rfc3339();
        snapshot.windows.push(QuotaWindow {
            id: "5h".into(),
            label: "5 小时窗口".into(),
            used_percent: Some(20.0),
            remaining_percent: Some(80.0),
            resets_at,
            remaining_amount: None,
            disabled: false,
            duration_mins: Some(300),
        });
        snapshot
    }

    #[test]
    fn quota_history_segments_identity_resets_and_replays() {
        let temp = tempfile::tempdir().unwrap();
        let directory = temp.path().canonicalize().unwrap();
        let directory = directory.as_path();
        let start = 1_700_000_000;
        let reset = start + 600;
        for (n, key, window_reset) in [
            (1, "a", reset),
            (2, "a", reset),
            (3, "b", reset),
            (4, "a", reset),
            (5, "a", reset + 600),
        ] {
            let sample = snapshot(start + n, Some(key), Some(window_reset));
            record(directory, "native-codex", "codex", None, &sample).unwrap();
            record(directory, "native-codex", "codex", None, &sample).unwrap();
        }
        let codex = History::read(directory, "native-codex", "codex");
        assert_eq!(codex.samples.len(), 5);
        assert!(
            codex
                .samples
                .iter()
                .all(|sample| sample.identity_verified && sample.scope == "account")
        );
        assert_eq!(
            codex
                .samples
                .iter()
                .map(|sample| sample.segment)
                .collect::<Vec<_>>(),
            vec![Some(1), Some(1), Some(2), Some(3), Some(4)]
        );
        assert_eq!(
            chrono::DateTime::parse_from_rfc3339(&codex.samples[0].observed_at)
                .unwrap()
                .timestamp(),
            start + 1
        );
        for (n, key, window_reset) in [
            (1, "key-a", Some(reset)),
            (2, "key-a", Some(reset)),
            (3, "key-b", Some(reset)),
            (4, "key-b", None),
        ] {
            let sample = snapshot(start + n, None, window_reset);
            record(directory, "minimax", "minimax-plan", Some(key), &sample).unwrap();
            record(directory, "minimax", "minimax-plan", Some(key), &sample).unwrap();
        }
        let minimax = History::read(directory, "minimax", "minimax-plan");
        assert!(
            minimax
                .samples
                .iter()
                .all(|sample| !sample.identity_verified && sample.scope == "credential")
        );
        assert_eq!(
            minimax
                .samples
                .iter()
                .map(|sample| sample.segment)
                .collect::<Vec<_>>(),
            vec![Some(1), Some(1), Some(2), None]
        );
        let claude = snapshot(start, None, None);
        for _ in 0..2 {
            record(directory, "native-claude", "claude", None, &claude).unwrap();
        }
        record(
            directory,
            "native-claude",
            "claude",
            None,
            &snapshot(start + 5, None, None),
        )
        .unwrap();
        let claude = History::read(directory, "native-claude", "claude");
        assert_eq!(claude.samples.len(), 1);
        assert_eq!(claude.samples[0].scope, "source");
        assert_eq!(claude.samples[0].segment, None);
    }
}
