use super::{
    CachedReport, CallSummary, Group, NativeSessions, SessionUsage, UsageReport, UsageTotals,
};
use crate::model_usage::{self, Contribution, UsageQuery};
use chrono::{DateTime, Duration, Utc};
use serde_json::{Value, json};
use std::{borrow::Cow, collections::HashSet, sync::Arc};

struct Batch {
    calls: Arc<Vec<CallSummary>>,
    usage: Arc<SessionUsage>,
}

struct Window {
    now: DateTime<Utc>,
    span: Option<Duration>,
    expires: DateTime<Utc>,
}

impl Window {
    fn observe(&mut self, at: DateTime<Utc>) {
        if at >= self.now {
            self.expires = self.expires.min(at);
        } else if let Some(span) = self.span
            && let Some(end) = at.checked_add_signed(span)
            && end >= self.now
        {
            self.expires = self.expires.min(end);
        }
    }
}

impl Batch {
    fn rows(
        &self,
        start: Option<DateTime<Utc>>,
        now: DateTime<Utc>,
    ) -> impl Iterator<Item = (&CallSummary, Option<&Group>)> {
        let split = self.usage.groups.iter().any(|g| {
            g.first_at.zip(g.last_at).is_some_and(|(first, last)| {
                (first < now && last >= now) || start.is_some_and(|s| first < s && last >= s)
            })
        });
        // Only sessions straddling an exact rolling boundary need individual
        // response times. Stream these directly from the existing call index.
        let (groups, calls): (&[Group], &[CallSummary]) = if split {
            (&[], &self.calls)
        } else {
            (&self.usage.groups, &[])
        };
        let mut seen = HashSet::new();
        groups
            .iter()
            .map(|g| (&self.calls[g.latest], Some(g)))
            .chain(
                calls
                    .iter()
                    .filter(move |c| c.kind == "model" && seen.insert(&c.id))
                    .map(|call| (call, None)),
            )
    }
}

fn contribution<'a>(
    call: &'a CallSummary,
    group: Option<&'a Group>,
    window: &mut Window,
) -> Contribution<'a> {
    let (time, first, provider_id, totals) = if let Some(group) = group {
        (
            group.last_at,
            group.first_at,
            Cow::Borrowed(group.provider_key.as_str()),
            Cow::Borrowed(&group.totals),
        )
    } else {
        let time = call.timestamp.as_deref().and_then(|s| s.parse().ok());
        let mut totals = UsageTotals::default();
        totals.add(
            call.usage.as_ref().unwrap_or(&super::Usage::default()),
            &crate::provider_cost::Cost::unknown("native_price_unconfirmed"),
        );
        (
            time,
            time,
            Cow::Owned(model_usage::provider_identity(
                call.provider.as_deref(),
                None,
                None,
            )),
            Cow::Owned(totals),
        )
    };
    if let Some(first) = first {
        window.observe(first);
    }
    Contribution {
        provider_id,
        provider: call.provider.as_deref(),
        endpoint: None,
        route_revision: None,
        model: call.model.as_deref(),
        time,
        session_id: Some(&call.session_id),
        request_id: None,
        totals,
    }
}

impl NativeSessions {
    /// Only called after the observation reader excluded gateway contributions
    /// and cross-source price evidence for this selection.
    pub(crate) fn indexed_usage(
        &self,
        query: &UsageQuery,
        now: DateTime<Utc>,
        gateway_partial: bool,
    ) -> Result<Option<Value>, String> {
        let Some(store) = &self.usage_store else {
            return Ok(None);
        };
        let state = self.lock().map_err(|e| e.message)?;
        let (as_of, status) = self.usage_status_locked(&query.agent, &state);
        let unified = query.source == "unified";
        let source_state = if unified {
            if gateway_partial { "partial" } else { "ready" }
        } else {
            &status
        };
        let mut filter = query.clone();
        filter.cursor = None;
        let render = |report: &UsageReport| -> Result<Option<Value>, String> {
            let page = report.page(query.clone(), as_of, source_state.into(), now)?;
            let mut value = serde_json::to_value(page).map_err(|_| "原生用量统计无效")?;
            if unified {
                value["nativeSourceState"] = json!(status);
                value["nativeSourceError"] = Value::Null;
            }
            Ok(Some(value))
        };
        let (revision, batches) = {
            if state
                .sources
                .iter()
                .any(|s| s.enabled && !self.source_active(&s.agent_id))
            {
                return Ok(None);
            }
            let cached = store.reports.lock().ok().and_then(|reports| {
                reports
                    .iter()
                    .find(|p| {
                        p.filter == filter
                            && p.revision == state.revision
                            && now >= p.created
                            && now < p.expires
                    })
                    .map(|p| p.report.clone())
            });
            if let Some(report) = cached {
                drop(state);
                return render(&report);
            }
            let mut batches = Vec::new();
            let family = self.directory().family(&query.agent);
            for file in super::super::unique_files(&state) {
                if family.is_some_and(|family| file.agent != family) {
                    continue;
                }
                let Some(usage) = &file.model_usage else {
                    return Ok(None);
                };
                batches.push(Batch {
                    calls: file.calls.clone(),
                    usage: usage.clone(),
                });
            }
            (state.revision, batches)
        };
        drop(state);
        let mut window = Window {
            now,
            span: query.days.map(|d| Duration::days(d.into())),
            expires: DateTime::<Utc>::MAX_UTC,
        };
        let (start, end) = query
            .window
            .map_or((window.span.map(|span| now - span), now), |w| {
                (Some(w.start), w.end.min(now))
            });
        let rows = batches
            .iter()
            .flat_map(|batch| batch.rows(start, end))
            .filter(|(call, _)| {
                self.directory().matches(
                    Some(&query.agent),
                    &call.agent_id,
                    call.agent_product_id.as_deref(),
                )
            })
            .map(|(call, group)| contribution(call, group, &mut window));
        let report = Arc::new(model_usage::aggregate_groups(query, rows, now));
        if report.cacheable
            && let Ok(state) = self.lock()
            && state.revision == revision
            && let Ok(mut reports) = store.reports.lock()
        {
            reports.retain(|p| p.filter != filter && p.revision == revision);
            reports.truncate(7);
            reports.push_front(CachedReport {
                filter,
                revision,
                created: now,
                expires: window.expires,
                report: report.clone(),
            });
        }
        render(&report)
    }
}
