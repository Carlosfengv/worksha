//! Model consumption from mutually exclusive observation sources, without billing inference.
use crate::sessions::Usage;
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::borrow::Cow;
use std::collections::{BTreeMap, HashSet};

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UsageQuery {
    pub agent: String,
    pub source: String,
    pub days: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub window: Option<crate::time_window::TimeWindow>,
    pub provider: Option<String>,
    pub model: Option<String>,
    pub cursor: Option<String>,
}
impl UsageQuery {
    pub fn validate(&self) -> Result<(), &'static str> {
        self.validate_with_directory(crate::agents::builtin_directory())
    }
    pub fn validate_with_directory(
        &self,
        directory: &crate::agents::AgentDirectory,
    ) -> Result<(), &'static str> {
        if !directory.valid_filter(&self.agent)
            || !["native", "gateway", "unified"].contains(&self.source.as_str())
            || (self.window.is_some() && self.days.is_some())
            || self.days.is_some_and(|days| ![1, 7, 30].contains(&days))
            || self
                .provider
                .as_ref()
                .is_some_and(|id| id.len() != 32 || !id.bytes().all(|b| b.is_ascii_hexdigit()))
            || self
                .model
                .as_ref()
                .is_some_and(|model| model.chars().count() > 200)
            || self
                .cursor
                .as_ref()
                .is_some_and(|cursor| cursor.len() > 100)
        {
            return Err("模型用量筛选无效");
        }
        Ok(())
    }
}
pub struct UsageRecord {
    pub cost: crate::provider_cost::Cost,
    pub id: String,
    pub model: Option<String>,
    pub provider: Option<String>,
    pub endpoint: Option<String>,
    pub route_revision: Option<u64>,
    pub time: Option<String>,
    pub usage: Usage,
    pub session_id: Option<String>,
    pub request_id: Option<String>,
}
#[derive(Clone, Default, Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Reported {
    input_tokens: usize,
    output_tokens: usize,
    cached_input_tokens: usize,
    cache_write_input_tokens: usize,
    reasoning_output_tokens: usize,
    total_tokens: usize,
}
#[derive(Clone, Default, Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UsageTotals {
    cost: crate::provider_cost::Totals,
    attempts: usize,
    missing_usage: usize,
    usage: Usage,
    reported: Reported,
}
impl UsageTotals {
    pub(crate) fn attempts_and_usage(&self) -> (usize, &Usage) {
        (self.attempts, &self.usage)
    }

    pub(crate) fn merge(&mut self, other: &Self) {
        self.cost.merge(&other.cost);
        self.attempts += other.attempts;
        self.missing_usage += other.missing_usage;
        self.usage.add(&other.usage);
        let (a, b) = (&mut self.reported, &other.reported);
        a.input_tokens += b.input_tokens;
        a.output_tokens += b.output_tokens;
        a.cached_input_tokens += b.cached_input_tokens;
        a.cache_write_input_tokens += b.cache_write_input_tokens;
        a.reasoning_output_tokens += b.reasoning_output_tokens;
        a.total_tokens += b.total_tokens;
    }

    pub(crate) fn add(&mut self, usage: &Usage, cost: &crate::provider_cost::Cost) {
        self.cost.add(cost);
        self.attempts += 1;
        self.missing_usage += usize::from(usage.total_tokens.is_none());
        self.usage.add(usage);
        self.reported.input_tokens += usize::from(usage.input_tokens.is_some());
        self.reported.output_tokens += usize::from(usage.output_tokens.is_some());
        self.reported.cached_input_tokens += usize::from(usage.cached_input_tokens.is_some());
        self.reported.cache_write_input_tokens +=
            usize::from(usage.cache_write_input_tokens.is_some());
        self.reported.reasoning_output_tokens +=
            usize::from(usage.reasoning_output_tokens.is_some());
        self.reported.total_tokens += usize::from(usage.total_tokens.is_some());
    }
}
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageProvider {
    id: String,
    name: Option<String>,
    endpoint: Option<String>,
    route_revision: Option<u64>,
}
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelUsage {
    #[serde(skip_serializing_if = "Option::is_none")]
    source: Option<&'static str>,
    provider_id: String,
    provider: Option<String>,
    endpoint: Option<String>,
    route_revision: Option<u64>,
    model: Option<String>,
    totals: UsageTotals,
    last_seen: Option<String>,
    session_id: Option<String>,
    request_id: Option<String>,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageSnapshot {
    pub query: UsageQuery,
    as_of: String,
    source_as_of: String,
    source_state: String,
    summary: UsageTotals,
    providers: Vec<UsageProvider>,
    items: Vec<ModelUsage>,
    total: usize,
    next_cursor: Option<String>,
    missing_time: usize,
}
fn hash(value: &[u8]) -> String {
    format!("{:x}", Sha256::digest(value))
}

/// The recorded tuple defines a model-history connection, independently of the
/// current Provider catalog. Keep every consumer on the same identity format.
pub(crate) fn provider_identity(
    provider: Option<&str>,
    endpoint: Option<&str>,
    revision: Option<u64>,
) -> String {
    hash(&serde_json::to_vec(&(provider, endpoint, revision)).unwrap_or_default())[..32].to_owned()
}

/// Borrow the grouping and drill-down fields from an authorized snapshot.
/// Keep the cost and token counters together when folding a precomputed group.
pub(crate) struct Contribution<'a> {
    pub provider_id: Cow<'a, str>,
    pub provider: Option<&'a str>,
    pub endpoint: Option<&'a str>,
    pub route_revision: Option<u64>,
    pub model: Option<&'a str>,
    pub time: Option<DateTime<Utc>>,
    pub session_id: Option<&'a str>,
    pub request_id: Option<&'a str>,
    pub totals: Cow<'a, UsageTotals>,
}

pub fn aggregate(
    query: UsageQuery,
    rows: Vec<UsageRecord>,
    source_as_of: String,
    source_state: String,
    now: DateTime<Utc>,
) -> Result<UsageSnapshot, &'static str> {
    query.validate()?;
    let mut seen = HashSet::new();
    let rows = rows.iter().filter_map(|row| {
        if !seen.insert(&row.id) {
            return None;
        }
        let mut totals = UsageTotals::default();
        totals.add(&row.usage, &row.cost);
        Some(Contribution {
            provider_id: provider_identity(
                row.provider.as_deref(),
                row.endpoint.as_deref(),
                row.route_revision,
            )
            .into(),
            provider: row.provider.as_deref(),
            endpoint: row.endpoint.as_deref(),
            route_revision: row.route_revision,
            model: row.model.as_deref(),
            time: row.time.as_deref().and_then(|t| t.parse().ok()),
            session_id: row.session_id.as_deref(),
            request_id: row.request_id.as_deref(),
            totals: Cow::Owned(totals),
        })
    });
    aggregate_groups(&query, rows, now).page(query, source_as_of, source_state, now)
}

pub(crate) struct UsageReport {
    revision: String,
    summary: UsageTotals,
    providers: Vec<UsageProvider>,
    items: Vec<ModelUsage>,
    missing_time: usize,
    pub cacheable: bool,
}

pub(crate) fn aggregate_groups<'a>(
    query: &UsageQuery,
    rows: impl IntoIterator<Item = Contribution<'a>>,
    now: DateTime<Utc>,
) -> UsageReport {
    let start = query.days.map(|days| now - Duration::days(days.into()));
    let mut groups = BTreeMap::new();
    let mut providers = BTreeMap::new();
    let mut summary = UsageTotals::default();
    let mut missing_time = 0;
    let needle = query.model.as_deref().map(str::to_lowercase);
    for row in rows {
        let time = row.time;
        let in_range = query
            .window
            .is_none_or(|window| time.is_some_and(|t| window.contains(t)))
            && time.is_none_or(|time| time < now)
            && start.is_none_or(|start| time.is_some_and(|time| time >= start));
        let id = row.provider_id;
        if in_range && !providers.contains_key(id.as_ref()) {
            providers.insert(
                id.clone(),
                UsageProvider {
                    id: id.to_string(),
                    name: row.provider.map(str::to_owned),
                    endpoint: row.endpoint.map(str::to_owned),
                    route_revision: row.route_revision,
                },
            );
        }
        if query
            .provider
            .as_ref()
            .is_some_and(|provider| provider != id.as_ref())
            || needle
                .as_ref()
                .is_some_and(|model| !row.model.unwrap_or("").to_lowercase().contains(model))
        {
            continue;
        }
        if time.is_none() {
            missing_time += row.totals.attempts;
        }
        if !in_range {
            continue;
        }
        summary.merge(&row.totals);
        let group = groups
            .entry((id.clone(), row.model))
            .or_insert_with(|| ModelUsage {
                source: (query.source == "unified").then_some(if row.request_id.is_some() {
                    "gateway"
                } else {
                    "native"
                }),
                provider_id: id.into_owned(),
                provider: row.provider.map(str::to_owned),
                endpoint: row.endpoint.map(str::to_owned),
                route_revision: row.route_revision,
                model: row.model.map(str::to_owned),
                totals: UsageTotals::default(),
                last_seen: None,
                session_id: None,
                request_id: None,
            });
        group.totals.merge(&row.totals);
        if group.last_seen.is_none()
            || time
                > group
                    .last_seen
                    .as_deref()
                    .and_then(|s| s.parse::<DateTime<Utc>>().ok())
        {
            group.last_seen = time.map(|time| time.to_rfc3339());
            group.session_id = row.session_id.map(str::to_owned);
            group.request_id = row.request_id.map(str::to_owned);
        }
    }
    let mut items: Vec<_> = groups.into_values().collect();
    items.sort_by(|a, b| {
        b.totals
            .usage
            .total_tokens
            .cmp(&a.totals.usage.total_tokens)
            .then(a.provider_id.cmp(&b.provider_id))
            .then(a.model.cmp(&b.model))
    });
    // Scan progress is live metadata. It must not invalidate an unchanged
    // list between page requests.
    let encoded = serde_json::to_vec(&(
        &items,
        &query.agent,
        &query.source,
        crate::time_window::period_key(query.days, query.window),
        &query.provider,
        &query.model,
    ))
    .unwrap_or_default();
    UsageReport {
        revision: hash(&encoded),
        cacheable: encoded.len() <= 1024 * 1024 && providers.len() <= 256,
        summary,
        providers: providers.into_values().collect(),
        items,
        missing_time,
    }
}

impl UsageReport {
    pub(crate) fn page(
        &self,
        query: UsageQuery,
        source_as_of: String,
        source_state: String,
        now: DateTime<Utc>,
    ) -> Result<UsageSnapshot, &'static str> {
        let revision = &self.revision;
        let total = self.items.len();
        let offset = match query.cursor.as_deref() {
            None => 0,
            Some(cursor) => {
                let (version, offset) = cursor.split_once(':').ok_or("模型用量分页无效")?;
                if version != revision {
                    return Err("模型用量已更新，请从第一页重新读取");
                }
                let offset: usize = offset.parse().map_err(|_| "模型用量分页无效")?;
                if offset > total || !offset.is_multiple_of(20) {
                    return Err("模型用量分页无效");
                }
                offset
            }
        };
        Ok(UsageSnapshot {
            query,
            as_of: now.to_rfc3339(),
            source_as_of,
            source_state,
            summary: self.summary.clone(),
            providers: self.providers.clone(),
            items: self.items[offset..total.min(offset + 20)].to_vec(),
            total,
            next_cursor: (offset + 20 < total).then(|| format!("{revision}:{}", offset + 20)),
            missing_time: self.missing_time,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn query() -> UsageQuery {
        UsageQuery {
            agent: "codex".into(),
            source: "native".into(),
            days: None,
            window: None,
            provider: None,
            model: None,
            cursor: None,
        }
    }
    fn now() -> DateTime<Utc> {
        DateTime::parse_from_rfc3339("2026-10-19T12:00:00Z")
            .unwrap()
            .with_timezone(&Utc)
    }
    fn row(id: &str, model: &str, endpoint: &str) -> UsageRecord {
        UsageRecord {
            cost: crate::provider_cost::Cost::unknown("native_price_unconfirmed"),
            id: id.into(),
            model: Some(model.into()),
            provider: Some("openai".into()),
            endpoint: Some(endpoint.into()),
            route_revision: None,
            time: Some("2026-10-19T10:00:00Z".into()),
            usage: Usage {
                input_tokens: Some(10),
                output_tokens: Some(5),
                cached_input_tokens: Some(4),
                cache_write_input_tokens: None,
                reasoning_output_tokens: Some(2),
                total_tokens: Some(15),
            },
            session_id: Some("codex:test".into()),
            request_id: None,
        }
    }
    fn snapshot(query: UsageQuery, rows: Vec<UsageRecord>) -> UsageSnapshot {
        aggregate(query, rows, now().to_rfc3339(), "ready".into(), now()).unwrap()
    }
    #[test]
    fn grouping_preserves_provider_endpoints_unknowns_zero_subsets_and_deduplicates_ids() {
        let mut missing = row("missing", "alpha", "https://one.example/v1");
        missing.usage = Usage {
            input_tokens: Some(3),
            ..Usage::default()
        };
        let mut zero = row("zero", "beta", "https://one.example/v1");
        zero.usage = Usage {
            input_tokens: Some(0),
            output_tokens: Some(0),
            total_tokens: Some(0),
            ..Usage::default()
        };
        let result = snapshot(
            query(),
            vec![
                row("a", "alpha", "https://one.example/v1"),
                row("a", "alpha", "https://one.example/v1"),
                missing,
                zero,
                row("b", "alpha", "https://two.example/v1"),
            ],
        );
        assert_eq!(result.summary.attempts, 4);
        assert_eq!(result.summary.usage.total_tokens, Some(30));
        assert_eq!(result.summary.usage.input_tokens, Some(23));
        assert_eq!(result.summary.usage.cached_input_tokens, Some(8));
        assert_eq!(result.summary.missing_usage, 1);
        assert_eq!(result.summary.reported.total_tokens, 3);
        assert_eq!(result.summary.reported.cache_write_input_tokens, 0);
        assert_eq!(result.items.len(), 3);
        assert_eq!(result.providers.len(), 2);
        let encoded = serde_json::to_value(&result).unwrap();
        assert!(encoded.get("subscription").is_none());
        let mut filtered = query();
        filtered.provider = Some(result.providers[0].id.clone());
        filtered.model = Some("ALP".into());
        let selected = snapshot(
            filtered,
            vec![
                row("a", "alpha", "https://one.example/v1"),
                row("b", "alpha", "https://two.example/v1"),
                row("c", "beta", "https://one.example/v1"),
            ],
        );
        assert_eq!(selected.items.len(), 1);
        assert_eq!(selected.summary.attempts, 1);
    }
    #[test]
    fn same_endpoint_with_different_route_snapshots_does_not_merge_credentials() {
        let mut a = row("a", "m", "https://gateway.example/v1");
        a.route_revision = Some(1);
        let mut b = row("b", "m", "https://gateway.example/v1");
        b.route_revision = Some(2);
        let result = snapshot(query(), vec![a, b]);
        assert_eq!(result.items.len(), 2);
        assert_eq!(result.providers.len(), 2);
        assert_eq!(result.summary.usage.total_tokens, Some(30));
    }
    #[test]
    fn date_filters_use_call_time_and_keep_unknown_times_explicit() {
        let make_rows = || {
            let mut rows = vec![
                row("boundary", "m", "e"),
                row("old", "m", "e"),
                row("end", "m", "e"),
                row("unknown", "m", "e"),
            ];
            rows[0].time = Some((now() - Duration::days(1)).to_rfc3339());
            rows[1].time =
                Some((now() - Duration::days(1) - Duration::milliseconds(1)).to_rfc3339());
            rows[2].time = Some(now().to_rfc3339());
            rows[3].time = None;
            rows
        };
        let all = snapshot(query(), make_rows());
        assert_eq!(all.summary.attempts, 3);
        assert_eq!(all.missing_time, 1);
        let mut filtered = query();
        filtered.days = Some(1);
        let recent = snapshot(filtered, make_rows());
        assert_eq!(recent.summary.attempts, 1);
        assert_eq!(recent.missing_time, 1);
    }
    #[test]
    fn pagination_summarizes_all_matching_groups_and_rejects_changed_snapshots() {
        let rows = || {
            (0..25)
                .map(|i| row(&i.to_string(), &format!("model-{i}"), "endpoint"))
                .collect::<Vec<_>>()
        };
        let first = snapshot(query(), rows());
        assert_eq!(first.summary.attempts, 25);
        assert_eq!(first.summary.cost.unknown_calls, 25);
        assert_eq!(first.items.len(), 20);
        let mut next = query();
        next.cursor = first.next_cursor;
        let second = snapshot(next.clone(), rows());
        assert_eq!(second.items.len(), 5);
        assert_eq!(second.summary.usage.total_tokens, Some(375));
        assert_eq!(second.summary.cost.unknown_calls, 25);
        assert!(second.next_cursor.is_none());
        let mut changed = rows();
        changed.push(row("new", "new-model", "endpoint"));
        assert!(aggregate(next.clone(), changed, "time".into(), "ready".into(), now()).is_err());
        next.source = "gateway".into();
        assert!(aggregate(next, rows(), "time".into(), "ready".into(), now()).is_err());
        let empty = snapshot(query(), vec![]);
        assert!(empty.summary.usage.total_tokens.is_none());
        assert_eq!(empty.summary.attempts, 0);
    }
}
