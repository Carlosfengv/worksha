//! OpenCode stores its own message ID, not the upstream response ID. Reconcile
//! usage in the disposable projection, without manufacturing an exact link in
//! the transcript, the gateway payload, the "linked" filter, or fee attribution.
use super::*;

pub(super) fn init(db: &Connection) -> Result<(), String> {
    db.execute_batch("CREATE TEMP TABLE dirty_opencode(session TEXT PRIMARY KEY);")
        .map_err(fail)?;
    for (event, row) in [("INSERT", "new"), ("DELETE", "old")] {
        db.execute_batch(&format!(
            "CREATE TEMP TRIGGER oc_gateway_{event} AFTER {event} ON attempts
               WHEN {row}.family='opencode' AND {row}.session IS NOT NULL BEGIN
                 INSERT OR IGNORE INTO dirty_opencode VALUES({row}.session);
               END;
             CREATE TEMP TRIGGER oc_native_{event} AFTER {event} ON native_base
               WHEN {row}.family='opencode' AND {row}.response IS NULL BEGIN
                 INSERT OR IGNORE INTO dirty_opencode
                 SELECT session FROM record_meta WHERE v={row}.v AND session IS NOT NULL;
               END;"
        ))
        .map_err(fail)?;
    }
    Ok(())
}

fn agrees(native: &requests::Request, attempt: &ModelObservation) -> bool {
    let Some(route) = &attempt.routing else {
        return false;
    };
    let (n, g) = (&native.usage, &attempt.usage);
    !route.binding_id.is_empty()
        && attempt.client.is_none()
        && attempt.status == "success"
        && native
            .native
            .as_ref()
            .is_some_and(|r| r.reported_status == "recorded")
        && native.model.is_some()
        && native.model == attempt.requested_model
        && native
            .agent_product_id
            .as_ref()
            .zip(attempt.agent_product_id.as_ref())
            .is_none_or(|(a, b)| a == b)
        && n.input_tokens.is_some()
        && g.input_tokens.is_some()
        && n.output_tokens.is_some()
        && g.output_tokens.is_some()
        && n.total_tokens.is_some_and(|count| count > 0)
        && g.total_tokens.is_some()
        && !requests::sources::different_usage(n, g)
        && native.provider
            == crate::providers::opencode_group(&format!("dynamic-{}", route.binding_id))
}

impl History {
    pub(super) fn refresh_opencode_coverage(&self) -> Result<(), String> {
        // An arriving/replaced attempt can invalidate a previously unique pair.
        // Re-evaluate the affected sessions from their immutable native bases.
        let mut dirty = self
            .db
            .prepare("SELECT session FROM dirty_opencode")
            .map_err(fail)?;
        let mut messages = self
            .db
            .prepare(
                "SELECT p.value, m.gateway_match, m.attempt_match
             FROM record_meta r JOIN native_base b ON b.v=r.v
             JOIN record_payloads p ON p.v=b.v
             JOIN current c ON c.kind='native' AND c.id=b.id JOIN record_meta m ON m.v=c.v
             WHERE r.kind='native' AND r.session=?1 AND b.family='opencode' AND b.response IS NULL
               AND b.label GLOB 'local_agent_*'",
            )
            .map_err(fail)?;
        let mut attempts = self
            .db
            .prepare(
                "SELECT start_ms,logical,raw FROM attempts
             WHERE family='opencode' AND session=?1 AND start_ms IS NOT NULL ORDER BY start_ms",
            )
            .map_err(fail)?;
        for session in dirty
            .query_map([], |r| r.get::<_, String>(0))
            .map_err(fail)?
        {
            let session = session.map_err(fail)?;
            let mut rows = messages.query([&session]).map_err(fail)?;
            let mut native = Vec::new();
            while let Some(r) = rows.next().map_err(fail)? {
                let raw: String = r.get(0).map_err(fail)?;
                let row = dashboard::native_value(&serde_json::from_str(&raw).map_err(fail)?)?;
                let old: (Option<String>, Option<String>) =
                    (r.get(1).map_err(fail)?, r.get(2).map_err(fail)?);
                native.push((row, old));
            }
            if native.is_empty() {
                continue;
            }
            let mut gateway = Vec::new();
            let mut rows = attempts.query([&session]).map_err(fail)?;
            while let Some(r) = rows.next().map_err(fail)? {
                let raw: String = r.get(2).map_err(fail)?;
                let attempt: ModelObservation = serde_json::from_str(&raw).map_err(fail)?;
                gateway.push((
                    r.get::<_, i64>(0).map_err(fail)?,
                    r.get::<_, String>(1).map_err(fail)?,
                    attempt,
                ));
            }
            // A send must start inside the native assistant message. No fuzzy
            // window or nearest-neighbour match, even for identical token counts.
            let mut uses = vec![0; gateway.len()];
            let mut pairs = vec![None; native.len()];
            for (i, (row, _)) in native.iter().enumerate() {
                let (Some(start), Some(end)) = (
                    timestamp(&row.started_at),
                    row.ended_at.as_deref().and_then(timestamp),
                ) else {
                    continue;
                };
                let lo = gateway.partition_point(|g| g.0 < start);
                let mut matches = 0;
                for (index, (at, _, attempt)) in gateway.iter().enumerate().skip(lo) {
                    if *at > end {
                        break;
                    }
                    if agrees(row, attempt) {
                        uses[index] += 1;
                        matches += 1;
                        pairs[i] = (matches == 1).then_some(index);
                    }
                }
            }
            for ((row, (old_request, old_attempt)), pair) in native.into_iter().zip(pairs) {
                let coverage = pair.filter(|&i| uses[i] == 1).map(|i| {
                    let (_, id, attempt) = &gateway[i];
                    (id.as_str(), attempt.id.as_str())
                });
                if coverage != old_request.as_deref().zip(old_attempt.as_deref()) {
                    self.insert_with_coverage(&row, coverage)?;
                }
            }
        }
        self.db
            .execute("DELETE FROM dirty_opencode", [])
            .map_err(fail)?;
        Ok(())
    }
}
