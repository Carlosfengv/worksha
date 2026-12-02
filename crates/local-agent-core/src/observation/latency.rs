use super::{ObservationStore, sql::History};
use crate::{
    Provider,
    providers::{fingerprint, upstream_accounts::AccountRef},
};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use serde::{Deserialize, Serialize};

const MIN_ATTEMPT_GAP_MS: i64 = 30_000;

pub struct Target<'a> {
    pub provider: &'a Provider,
    pub account: Option<&'a AccountRef>,
}

impl Target<'_> {
    fn key(&self) -> String {
        crate::providers::files::hash(
            &serde_json::to_vec(&(
                &self.provider.id,
                self.provider.revision,
                fingerprint(self.provider),
                self.account,
            ))
            .expect("serializable latency target"),
        )
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Metrics {
    pub attempts: u64,
    pub reported_attempts: u64,
    pub reported_tokens: u64,
    pub attempt_ms: Option<i64>,
    pub probe_ttft_ms: Option<f64>,
    pub sample_ms: Option<i64>,
    pub result: Option<String>,
    pub http_status: Option<u16>,
    pub blocked_until_ms: Option<i64>,
}

#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Totals {
    pub attempts: u64,
    pub reported_attempts: u64,
    pub reported_tokens: u64,
}

pub struct Outcome {
    pub result: &'static str,
    pub ttft_ms: Option<f64>,
    pub total_tokens: Option<u64>,
    pub http_status: Option<u16>,
    pub blocked_until_ms: Option<i64>,
}

pub(super) fn initialize(db: &Connection) -> rusqlite::Result<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS model_latency_probes(
           target TEXT PRIMARY KEY, attempt TEXT NOT NULL, value TEXT NOT NULL CHECK(json_valid(value))
         ) WITHOUT ROWID;",
    )
}

fn unavailable(_: impl std::fmt::Display) -> String {
    "测速样本和独立用量账本暂不可用".into()
}

fn metrics(db: &Connection, key: &str) -> Result<Metrics, String> {
    db.query_row(
        "SELECT value FROM model_latency_probes WHERE target=?1",
        [key],
        |r| r.get::<_, String>(0),
    )
    .optional()
    .map_err(unavailable)?
    .map(|text| serde_json::from_str(&text).map_err(unavailable))
    .transpose()
    .map(Option::unwrap_or_default)
}

impl ObservationStore {
    pub fn begin_latency_probe(
        &self,
        target: &Target<'_>,
        attempt: &str,
        now: i64,
    ) -> Result<bool, String> {
        let key = target.key();
        self.2.check().map_err(|_| unavailable("source"))?;
        let tx = Transaction::new_unchecked(&self.0, TransactionBehavior::Immediate)
            .map_err(unavailable)?;
        let mut current = metrics(&tx, &key)?;
        if current.blocked_until_ms.is_some_and(|until| now < until)
            || current
                .attempt_ms
                .is_some_and(|last| now.saturating_sub(last) < MIN_ATTEMPT_GAP_MS)
        {
            return Ok(false);
        }
        current.attempts = current.attempts.saturating_add(1);
        current.attempt_ms = Some(now);
        current.result = Some("pending".into());
        current.http_status = None;
        current.blocked_until_ms = None;
        let value = serde_json::to_string(&current).map_err(unavailable)?;
        tx.execute(
            "INSERT INTO model_latency_probes VALUES(?1,?2,?3)
             ON CONFLICT(target) DO UPDATE SET attempt=excluded.attempt,value=excluded.value",
            params![key, attempt, value],
        )
        .map_err(unavailable)?;
        tx.commit().map_err(unavailable)?;
        Ok(true)
    }

    pub fn skip_latency_probe(
        &self,
        target: &Target<'_>,
        reason: &str,
        now: i64,
    ) -> Result<(), String> {
        let key = target.key();
        self.2.check().map_err(|_| unavailable("source"))?;
        let tx = Transaction::new_unchecked(&self.0, TransactionBehavior::Immediate)
            .map_err(unavailable)?;
        let mut current = metrics(&tx, &key)?;
        if current.result.as_deref() == Some("pending")
            && current
                .attempt_ms
                .is_some_and(|last| now.saturating_sub(last) < MIN_ATTEMPT_GAP_MS)
        {
            return Ok(());
        }
        current.result = Some(reason.into());
        let value = serde_json::to_string(&current).map_err(unavailable)?;
        tx.execute(
            "INSERT INTO model_latency_probes VALUES(?1,'',?2)
             ON CONFLICT(target) DO UPDATE SET value=excluded.value",
            params![key, value],
        )
        .map_err(unavailable)?;
        tx.commit().map_err(unavailable)
    }

    pub fn finish_latency_probe(
        &self,
        target: &Target<'_>,
        attempt: &str,
        outcome: Outcome,
        now: i64,
    ) -> Result<(), String> {
        let key = target.key();
        self.2.check().map_err(|_| unavailable("source"))?;
        let tx = Transaction::new_unchecked(&self.0, TransactionBehavior::Immediate)
            .map_err(unavailable)?;
        let mut current = metrics(&tx, &key)?;
        if current.result.as_deref() != Some("pending") {
            return Ok(());
        }
        if let Some(ttft) = outcome.ttft_ms.filter(|ms| ms.is_finite() && *ms > 0.0) {
            current.probe_ttft_ms = Some(ttft);
            current.sample_ms = Some(now);
        }
        if let Some(tokens) = outcome.total_tokens {
            current.reported_attempts = current.reported_attempts.saturating_add(1);
            current.reported_tokens = current.reported_tokens.saturating_add(tokens);
        }
        current.result = Some(outcome.result.into());
        current.http_status = outcome.http_status;
        current.blocked_until_ms = outcome.blocked_until_ms;
        let value = serde_json::to_string(&current).map_err(unavailable)?;
        tx.execute(
            "UPDATE model_latency_probes SET value=?3 WHERE target=?1 AND attempt=?2",
            params![key, attempt, value],
        )
        .map_err(unavailable)?;
        tx.commit().map_err(unavailable)
    }
}

#[derive(Default)]
pub struct Traffic {
    pub ttft_ms: Option<f64>,
    pub last_sample_ms: Option<i64>,
    pub rejected: bool,
}

impl History {
    pub fn latency_probe_totals(&self) -> Result<Totals, String> {
        let mut stmt = self
            .db
            .prepare_cached("SELECT value FROM model_latency_probes")
            .map_err(unavailable)?;
        let mut rows = stmt.query([]).map_err(unavailable)?;
        let mut totals = Totals::default();
        while let Some(row) = rows.next().map_err(unavailable)? {
            let raw: String = row.get(0).map_err(unavailable)?;
            let metrics: Metrics = serde_json::from_str(&raw).map_err(unavailable)?;
            totals.attempts = totals.attempts.saturating_add(metrics.attempts);
            totals.reported_attempts = totals
                .reported_attempts
                .saturating_add(metrics.reported_attempts);
            totals.reported_tokens = totals
                .reported_tokens
                .saturating_add(metrics.reported_tokens);
        }
        Ok(totals)
    }

    pub fn latency_probe_metrics(&self, target: &Target<'_>) -> Result<Metrics, String> {
        metrics(&self.db, &target.key())
    }

    pub fn latency_traffic(
        &self,
        target: &Target<'_>,
        since_ms: i64,
        now_ms: i64,
    ) -> Result<Traffic, String> {
        let since =
            chrono::DateTime::from_timestamp_millis(since_ms).ok_or_else(|| unavailable("time"))?;
        let now =
            chrono::DateTime::from_timestamp_millis(now_ms).ok_or_else(|| unavailable("time"))?;
        let mut stmt = self.db.prepare_cached(
            "SELECT started_at, json_extract(value, '$.firstTextMs'), json_extract(value, '$.httpStatus'),
                    json_extract(value, '$.status')
             FROM model_observations
             WHERE started_at>=?1 AND started_at<=?2
               AND json_extract(value, '$.providerId')=?3
               AND COALESCE(json_extract(value, '$.routedModel'),json_extract(value, '$.model'))=?4
               AND json_extract(value, '$.endpoint')=?5
               AND json_extract(value, '$.routing.providerRevision')=?6
               AND json_extract(value, '$.routing.service.upstreamAccount.id') IS ?7
               AND json_extract(value, '$.routing.service.upstreamAccount.revision') IS ?8
               AND json_extract(value, '$.routing.trace') IS NULL
             ORDER BY started_at DESC LIMIT 8",
        ).map_err(unavailable)?;
        let mut rows = stmt
            .query(params![
                since.to_rfc3339(),
                now.to_rfc3339(),
                target.provider.id,
                target.provider.model,
                target.provider.endpoint,
                i64::try_from(target.provider.revision).map_err(unavailable)?,
                target.account.map(|account| &account.id),
                target.account.map(|account| i64::from(account.revision)),
            ])
            .map_err(unavailable)?;
        let mut traffic = Traffic::default();
        let mut weighted = 0.0;
        let mut weights = 0.0;
        let mut weight = 1.0;
        let mut access = None;
        while let Some(row) = rows.next().map_err(unavailable)? {
            let status: Option<u16> = row.get(2).map_err(unavailable)?;
            if access.is_none() {
                access = match status {
                    Some(401 | 403) => Some(true),
                    Some(200..=299) => Some(false),
                    _ => None,
                };
            }
            if row.get::<_, String>(3).map_err(unavailable)? != "success" {
                continue;
            }
            let ms = row.get::<_, Option<f64>>(1).map_err(unavailable)?;
            if let Some(ms) = ms.filter(|v| v.is_finite() && *v > 0.0) {
                if traffic.last_sample_ms.is_none() {
                    traffic.last_sample_ms =
                        super::sql::timestamp(&row.get::<_, String>(0).map_err(unavailable)?);
                }
                weighted += weight * ms;
                weights += weight;
                weight *= 0.65;
            }
        }
        traffic.ttft_ms = (weights > 0.0).then(|| weighted / weights);
        traffic.rejected = access.unwrap_or(false);
        Ok(traffic)
    }
}
