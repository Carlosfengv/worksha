use super::aggregates::quote;
use super::*;
use crate::sessions::CallCatalog;
use chrono::{DateTime, Duration, Utc};
impl History {
    // Keep only execution metadata, in the same savepoint as the authorized
    // request catalog. Ordinary tools and MCP results are not extra calls.
    pub(super) fn sync_overview_mcp(
        &self,
        removed: Option<&CallCatalog>,
        added: &CallCatalog,
    ) -> Result<(), String> {
        let mut changed = 0;
        if let Some(removed) = removed {
            for call in removed.iter().filter(|c| c.kind == "mcp") {
                changed += execute(&self.db, "DELETE FROM overview_mcp WHERE id=?1", [&call.id])
                    .map_err(fail)?;
            }
        } else {
            changed = execute(&self.db, "DELETE FROM overview_mcp", []).map_err(fail)?;
        }
        for call in added.iter().filter(|c| c.kind == "mcp") {
            let Some(time) = call.timestamp.as_deref().and_then(timestamp) else {
                continue;
            };
            changed += execute(
                &self.db,
                "INSERT OR IGNORE INTO overview_mcp VALUES(?1,?2,?3,?4,?5)",
                params![
                    call.id,
                    call.agent_id,
                    self.directory
                        .group(&call.agent_id, call.agent_product_id.as_deref()),
                    call.session_id,
                    time
                ],
            )
            .map_err(fail)?;
        }
        // MCP-only file changes do not advance the model request clock.
        if changed > 0 || self.native_revision.is_none() {
            self.analysis_cache.borrow_mut().clear();
        }
        Ok(())
    }

    /// The calendar-day card covers all gateway attempts, independently of
    /// the sliding analysis window. A retry can start on a different day.
    pub fn today_gateway_cost(&self, now: DateTime<Utc>) -> Result<Value, String> {
        let offset = Duration::hours(8);
        let start = (now + offset)
            .date_naive()
            .and_time(chrono::NaiveTime::MIN)
            .and_utc()
            - offset;
        let mut statement = self
            .db
            .prepare_cached(
                "SELECT cost_basis, count(*), sum(cost_usd) FROM attempts
             WHERE start_ms >= ?1 AND start_ms < ?2 GROUP BY cost_basis",
            )
            .map_err(fail)?;
        let groups = statement
            .query_map(
                params![start.timestamp_millis(), now.timestamp_millis()],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        sql_count(r, 1)?,
                        r.get::<_, Option<f64>>(2)?,
                    ))
                },
            )
            .map_err(fail)?;
        let mut cost = super::super::AnalysisCost::default();
        let mut reasons = std::collections::BTreeMap::new();
        let mut subscriptions = 0;
        for group in groups {
            let (basis, count, amount) = group.map_err(fail)?;
            match (basis.as_str(), amount) {
                ("actual", Some(_)) => cost.actual_usd = amount,
                ("estimated", Some(_)) => cost.estimated_usd = amount,
                ("subscription_quota", _) => subscriptions = count,
                _ => {
                    cost.unknown_attempts += count;
                    reasons.insert(basis, count);
                }
            }
        }
        let mut result = value(&cost)?;
        result["windowStart"] = json!(start.to_rfc3339());
        result["subscriptionAttempts"] = json!(subscriptions);
        result["unknownReasons"] = json!(reasons);
        Ok(result)
    }

    pub(super) fn update_analysis(
        &self,
        key: &str,
        rows: &[ModelObservation],
    ) -> Result<(), String> {
        execute(
            &self.db,
            "DELETE FROM analyses WHERE kind='gateway' AND id=?1",
            [key],
        )
        .map_err(fail)?;
        if rows.is_empty() {
            return Ok(());
        }
        let mut cost = super::super::AnalysisCost::default();
        let mut usage = Usage::default();
        let (mut cache_in, mut cache_read) = (0u128, 0u128);
        let mut first = &rows[0];
        let mut partial = false;
        let mut provisional = false;
        for row in rows {
            if row.started_at < first.started_at
                || (row.started_at == first.started_at && row.id > first.id)
            {
                first = row;
            }
            if let Some((input, cached)) = row.usage.cache_sample() {
                cache_in += u128::from(input);
                cache_read += u128::from(cached);
            }
            usage.add(&row.usage);
            partial |= row.usage.total_tokens.is_none() || row.status != "success";
            provisional |= row.status == "in_progress";
            cost.add(&crate::provider_cost::observed(row));
        }
        execute(
            &self.db,
            "INSERT INTO analyses VALUES(?1,'gateway',?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14)",
            params![
                key,
                crate::agents::group(&first.agent_id, first.agent_product_id.as_deref()),
                first.model,
                timestamp(&first.started_at),
                usage.total_tokens.map(|n| n.to_string()),
                partial,
                provisional,
                encode(&cost)?,
                rows.len() as i64,
                usage.input_tokens.map(|n| n as f64),
                usage.output_tokens.map(|n| n as f64),
                usage.cached_input_tokens.map(|n| n as f64),
                cache_in as f64,
                cache_read as f64
            ],
        )
        .map_err(fail)?;
        Ok(())
    }
    pub fn native_analysis_matches(&self, revision: u64) -> bool {
        self.native_analysis_revision == Some(revision)
    }
    pub fn sync_native_analysis(
        &mut self,
        catalog: &crate::projects::ProjectCatalog,
    ) -> Result<usize, String> {
        self.use_directory(catalog.calls.directory())?;
        if self.native_analysis_matches(catalog.revision) {
            return Ok(0);
        }
        let (removed, added) = catalog.calls.delta(&self.native_analysis_calls);
        let incoming: HashSet<_> = if removed.is_empty() {
            HashSet::new()
        } else {
            added
                .iter()
                .flat_map(|c| c.iter())
                .filter(|c| c.kind == "model")
                .map(|c| c.id.as_str())
                .collect()
        };
        let partial: HashMap<_, _> = catalog
            .sessions
            .iter()
            .map(|s| (s.id.as_str(), s.partial))
            .collect();
        self.db
            .execute_batch("SAVEPOINT native_analysis_sync")
            .map_err(fail)?;
        let result = (|| {
            if self.native_analysis_calls.is_empty() {
                execute(&self.db, "DELETE FROM analyses WHERE kind='native'", []).map_err(fail)?;
            }
            for call in removed
                .iter()
                .flat_map(|c| c.iter())
                .filter(|c| c.kind == "model" && !incoming.contains(c.id.as_str()))
            {
                execute(
                    &self.db,
                    "DELETE FROM analyses WHERE id=?1 AND kind='native'",
                    [format!("native-{}", call.id)],
                )
                .map_err(fail)?;
            }
            let mut loaded = 0;
            let unknown = Usage::default();
            for call in added
                .iter()
                .flat_map(|c| c.iter())
                .filter(|c| c.kind == "model")
            {
                let usage = call.usage.as_ref().unwrap_or(&unknown);
                let (cache_in, cache_read) = usage.cache_sample().unwrap_or_default();
                loaded += execute(
                    &self.db,
                    "INSERT INTO analyses VALUES(?1,'native',?2,?3,?4,?5,?6,0,?7,0,?8,?9,?10,?11,?12)
                     ON CONFLICT(id) DO UPDATE SET
                       kind=excluded.kind,agent=excluded.agent,model=excluded.model,time=excluded.time,
                       tokens=excluded.tokens,partial=excluded.partial,provisional=excluded.provisional,
                       cost=excluded.cost,attempts=excluded.attempts,input_tokens=excluded.input_tokens,
                       output_tokens=excluded.output_tokens,cached_input_tokens=excluded.cached_input_tokens,
                       cache_in=excluded.cache_in,cache_read=excluded.cache_read
                     WHERE (analyses.kind,analyses.agent,analyses.model,analyses.time,analyses.tokens,
                            analyses.partial,analyses.provisional,analyses.cost,analyses.attempts,
                            analyses.input_tokens,analyses.output_tokens,analyses.cached_input_tokens,
                            analyses.cache_in,analyses.cache_read)
                       IS NOT (excluded.kind,excluded.agent,excluded.model,excluded.time,excluded.tokens,
                               excluded.partial,excluded.provisional,excluded.cost,excluded.attempts,
                               excluded.input_tokens,excluded.output_tokens,excluded.cached_input_tokens,
                               excluded.cache_in,excluded.cache_read)",
                    params![
                        format!("native-{}", call.id),
                        crate::agents::group(&call.agent_id, call.agent_product_id.as_deref()),
                        call.model,
                        call.timestamp.as_deref().and_then(timestamp),
                        usage.total_tokens.map(|n| n.to_string()),
                        partial
                            .get(call.session_id.as_str())
                            .copied()
                            .unwrap_or(false),
                        encode(&super::super::AnalysisCost {
                            unknown_attempts: 1,
                            ..Default::default()
                        })?,
                        usage.input_tokens.map(|n| n as f64),
                        usage.output_tokens.map(|n| n as f64),
                        usage.cached_input_tokens.map(|n| n as f64),
                        cache_in as f64,
                        cache_read as f64
                    ],
                )
                .map_err(fail)?;
            }
            self.db
                .execute_batch("RELEASE native_analysis_sync")
                .map_err(fail)?;
            Ok(loaded)
        })();
        if result.is_err() {
            let _ = self
                .db
                .execute_batch("ROLLBACK TO native_analysis_sync;RELEASE native_analysis_sync");
        } else {
            self.native_analysis_calls = catalog.calls.clone();
            self.native_analysis_revision = Some(catalog.revision);
        }
        result
    }
    pub fn set_native_analysis(
        &mut self,
        revision: u64,
        rows: &[super::super::AnalysisRow],
    ) -> Result<(), String> {
        self.analysis_cache.borrow_mut().clear();
        execute(&self.db, "DELETE FROM analyses WHERE kind='native'", []).map_err(fail)?;
        for (i, r) in rows.iter().enumerate() {
            let (cache_in, cache_read) = r.usage.cache_sample().unwrap_or_default();
            execute(
                &self.db,
                "INSERT INTO analyses VALUES(?1,'native',?2,?3,?4,?5,?6,?7,?8,0,?9,?10,?11,?12,?13)",
                params![
                    format!("native-{i}"),
                    r.agent,
                    r.model,
                    r.time.as_deref().and_then(timestamp),
                    r.usage.total_tokens.map(|n| n.to_string()),
                    r.partial,
                    r.provisional,
                    encode(&r.cost)?,
                    r.usage.input_tokens.map(|n| n as f64),
                    r.usage.output_tokens.map(|n| n as f64),
                    r.usage.cached_input_tokens.map(|n| n as f64),
                    cache_in as f64,
                    cache_read as f64
                ],
            )
            .map_err(fail)?;
        }
        self.native_analysis_revision = Some(revision);
        self.native_analysis_calls.clear();
        Ok(())
    }
    pub fn analysis(
        &self,
        q: &super::super::OverviewQuery,
        now: DateTime<Utc>,
    ) -> Result<Value, String> {
        q.validate_with_external(&self.directory, &self.external_agents)?;
        if let Some(result) = self.cached_analysis(q, now)? {
            return Ok(result);
        }
        let seconds = match q.range {
            6 | 12 => 1800,
            24 => 3600,
            720 => 86400,
            _ => 21600,
        };
        if q.provider.is_some() || q.dimension == "provider" {
            return self.provider_analysis(q, now, seconds);
        }
        let n = i64::from(q.range) * 3600 / seconds;
        let end = now.timestamp_millis();
        let start = end - i64::from(q.range) * 3600000;
        let agent = q
            .agent
            .as_ref()
            .map(|a| format!("agent_group_matches({},agent)", quote(a)))
            .unwrap_or("1".into());
        let interval = format!("time>={start} AND time<{end}");
        let unified = q.source == "unified";
        let (full, from, gateway_from) = if unified {
            let native_projection =
                "id,'native' kind,agent,model,time,tokens,partial,0 provisional,
                '{\"unknownAttempts\":1}' cost,0 attempts,input_tokens,output_tokens,cached_input_tokens,cache_in,cache_read";
            let native_matching = request_cells::overview_scope(&agent, start, end, true, false);
            let gateway = "SELECT * FROM analyses WHERE kind='gateway'";
            let scoped_gateway = format!("{gateway} AND {agent} AND {interval}");
            (
                format!(
                    "({gateway} UNION ALL SELECT {native_projection} FROM native_overview_facts) WHERE {agent}"
                ),
                format!(
                    "({scoped_gateway}
                    UNION ALL SELECT {native_projection} FROM {native_matching})"
                ),
                Some(format!("({scoped_gateway})")),
            )
        } else {
            let full = format!("analyses WHERE kind={} AND {agent}", quote(&q.source));
            let from = format!("(SELECT * FROM {full} AND {interval})");
            (full, from, None)
        };
        let expr = match q.metric.as_str() {
            "calls" => "1",
            "tokens" => "CAST(tokens AS REAL)",
            _ => {
                "CASE WHEN json_extract(cost,'$.actualUsd') IS NOT NULL OR json_extract(cost,'$.estimatedUsd') IS NOT NULL THEN (coalesce(json_extract(cost,'$.actualUsd'),0)+coalesce(json_extract(cost,'$.estimatedUsd'),0))*1000000 END"
            }
        };
        let partial = match q.metric.as_str() {
            "tokens" => "partial",
            "cost" => "json_extract(cost,'$.unknownAttempts')>0",
            _ => "0",
        };
        let columns = format!(
            "count(*),count({expr}),sum({expr}),coalesce(sum(CASE WHEN {expr} IS NULL OR ({partial}) THEN 1 ELSE 0 END),0)"
        );
        let totals = |r: &rusqlite::Row<'_>, offset: usize| -> rusqlite::Result<Value> {
            let count = sql_count(r, offset)?;
            let known = sql_count(r, offset + 1)?;
            let missing = sql_count(r, offset + 3)?;
            Ok(
                json!({"value":if count==0 {Some(0.0)} else if known>0 {r.get::<_,Option<f64>>(offset+2)?} else {None},"samples":count,"missing":missing,"reported":count-missing}),
            )
        };
        let raw_total = || {
            let sources = if unified {
                ",count(*) FILTER(WHERE kind='gateway')"
            } else {
                ",0"
            };
            self.db
                .query_row(&format!("SELECT {columns}{sources} FROM {from}"), [], |r| {
                    Ok((totals(r, 0)?, sql_count(r, 4)?))
                })
                .map_err(fail)
        };
        // Small nonnegative integer sums are exact in f64, so their dimension
        // and chart summaries can share one compact pass. Money and large token
        // totals retain the original row order to preserve floating additions.
        let raw_from = from.clone();
        // Keep the same filtered, deduplicated rows even when the chart shows calls or cost.
        let known: [Option<f64>; 5] = self
            .db
            .query_row(
                &format!(
                    "SELECT sum(CAST(tokens AS REAL)),sum(input_tokens),sum(output_tokens),
                                 sum(cached_input_tokens),sum(cache_read)/nullif(sum(cache_in),0) FROM {raw_from}"
                ),
                [],
                |r| Ok([r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?]),
            )
            .map_err(fail)?;
        let compact_columns =
            "coalesce(sum(samples),0),coalesce(sum(known),0),sum(total),coalesce(sum(missing),0)";
        let compact = if q.source != "gateway" && matches!(q.metric.as_str(), "calls" | "tokens") {
            self.db.execute_batch("CREATE TEMP TABLE IF NOT EXISTS analysis_cells(agent TEXT,model TEXT,time INTEGER,samples INTEGER,known INTEGER,total REAL,missing INTEGER,gateway INTEGER);DELETE FROM analysis_cells;").map_err(fail)?;
            let sources = if unified {
                "count(*) FILTER(WHERE kind='gateway')"
            } else {
                "0"
            };
            let bucket = format!("(time-{start})/{}", seconds * 1000);
            let compact_native = if let Some(gateway) = &gateway_from {
                let start_at = DateTime::from_timestamp_millis(start).ok_or("统计日期越界")?;
                let end_at = DateTime::from_timestamp_millis(end).ok_or("统计日期越界")?;
                let query = requests::Query {
                    source: Some("unified".into()),
                    agent: q.agent.clone(),
                    start: Some(start_at.to_rfc3339()),
                    end: Some(end_at.to_rfc3339()),
                    ..Default::default()
                };
                self.native_overview_cells(
                    &query, now, (start_at, end_at, Duration::seconds(seconds)),
                )?.map(|native| {
                    let count = "CAST(json_extract(stats,'$.requests') AS INTEGER)";
                    let (known, total, missing) = if q.metric == "tokens" {
                        ("known_tokens", "CAST(json_extract(stats,'$.usage.totalTokens') AS REAL)", "missing_tokens")
                    } else {
                        (count, count, "0")
                    };
                    format!("WITH inputs(agent,model,time,samples,known,total,missing,gateway) AS (
                      SELECT agent,model,min(time),{columns},count(*) FROM {gateway} GROUP BY agent,model,{bucket}
                      UNION ALL
                      SELECT agent,model,time,{count},{known},{total},{missing},0 FROM {native}
                    )
                    INSERT INTO analysis_cells SELECT agent,model,min(time),{compact_columns},sum(gateway)
                    FROM inputs GROUP BY agent,model,{bucket} LIMIT 65537")
                })
            } else {
                None
            };
            let insert = compact_native.unwrap_or_else(|| format!(
                "INSERT INTO analysis_cells SELECT agent,model,min(time),{columns},{sources} FROM {from} GROUP BY agent,model,{bucket} LIMIT 65537"
            ));
            execute(&self.db, &insert, []).map_err(fail)?;
            self.db.query_row(
                &format!("SELECT {compact_columns},coalesce(sum(gateway),0),count(*)<=65536 FROM analysis_cells"),
                [],
                |r| {
                    let total = totals(r, 0)?;
                    let reusable = r.get::<_, bool>(5)?
                        && total["value"].as_f64().is_none_or(|n| n <= 9_007_199_254_740_991.0);
                    Ok(reusable.then_some((total, sql_count(r, 4)?)))
                },
            ).map_err(fail)?
        } else {
            None
        };
        let reuse_cells = compact.is_some();
        let (total, gateway_count) = match compact {
            Some(tuple) => tuple,
            None => raw_total()?,
        };
        let from = if reuse_cells {
            "analysis_cells".into()
        } else {
            from
        };
        let columns = if reuse_cells {
            compact_columns.into()
        } else {
            columns
        };
        let dimension_values = |column: &str| -> Result<Vec<Value>, String> {
            let mut statement = self
                .db
                .prepare(&format!(
                    "SELECT {column},{columns} FROM {from} GROUP BY {column} ORDER BY {column}"
                ))
                .map_err(fail)?;
            statement
                .query_map([], |r| {
                    let mut v = totals(r, 1)?;
                    v["id"] = json!(r.get::<_, String>(0)?);
                    v.as_object_mut().unwrap().remove("reported");
                    Ok(v)
                })
                .map_err(fail)?
                .collect::<rusqlite::Result<Vec<_>>>()
                .map_err(fail)
        };
        let agents = dimension_values("agent")?;
        let models = dimension_values("coalesce(model,'模型未知')")?;
        let group = if q.dimension == "agent" {
            "agent"
        } else {
            "coalesce(model,'模型未知')"
        };
        let keys = if q.dimension == "agent" {
            &agents
        } else {
            &models
        };
        // Aggregate all populated buckets/groups in two passes. Empty cells
        // are filled from the complete dimension list, as in the canonical view.
        let bucket = format!("(time-{start})/{}", seconds * 1000);
        let mut bucket_totals = HashMap::new();
        let mut grouped = HashMap::new();
        {
            let mut statement = self
                .db
                .prepare(&format!("SELECT {bucket},{columns} FROM {from} GROUP BY 1"))
                .map_err(fail)?;
            let rows = statement
                .query_map([], |r| Ok((r.get::<_, i64>(0)?, totals(r, 1)?)))
                .map_err(fail)?;
            for row in rows {
                let (id, v) = row.map_err(fail)?;
                bucket_totals.insert(id, v);
            }
            let mut statement = self
                .db
                .prepare(&format!(
                    "SELECT {bucket},{group},{columns} FROM {from} GROUP BY 1,2"
                ))
                .map_err(fail)?;
            let rows = statement
                .query_map([], |r| {
                    Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, totals(r, 2)?))
                })
                .map_err(fail)?;
            for row in rows {
                let (id, key, v) = row.map_err(fail)?;
                grouped.insert((id, key), v);
            }
        }
        let empty = json!({"value":0.0,"samples":0,"missing":0,"reported":0});
        let mut buckets = vec![];
        for i in 0..n {
            let at = start + i * seconds * 1000;
            let next = at + seconds * 1000;
            let total = bucket_totals.get(&i).unwrap_or(&empty);
            let groups: Vec<_> = keys
                .iter()
                .map(|key| {
                    let id = key["id"].as_str().unwrap();
                    let mut v = grouped
                        .remove(&(i, id.to_owned()))
                        .unwrap_or_else(|| empty.clone());
                    v["id"] = json!(id);
                    v.as_object_mut().unwrap().remove("reported");
                    v
                })
                .collect();
            buckets.push(json!({"start":DateTime::from_timestamp_millis(at).unwrap().to_rfc3339(),"end":DateTime::from_timestamp_millis(next).unwrap().to_rfc3339(),"groups":groups,"value":total["value"],"missing":total["missing"]}));
        }
        let cost_from = gateway_from.as_deref().unwrap_or(&raw_from);
        let native_count = if unified {
            total["samples"]
                .as_u64()
                .unwrap_or(0)
                .saturating_sub(gateway_count as u64)
        } else {
            0
        };
        let cost=self.db.query_row(&format!("SELECT sum(json_extract(cost,'$.actualUsd')),sum(json_extract(cost,'$.estimatedUsd')),coalesce(sum(json_extract(cost,'$.unknownAttempts')),0),coalesce(sum(provisional),0) FROM {cost_from}"),[],|r|Ok((r.get::<_,Option<f64>>(0)?,r.get::<_,Option<f64>>(1)?,sql_count(r,2)? as u64+native_count,sql_count(r,3)?))).map_err(fail)?;
        let missing: usize = self
            .db
            .query_row(
                &format!("SELECT count(*) FROM {full} AND time IS NULL"),
                [],
                |r| sql_count(r, 0),
            )
            .map_err(fail)?;
        let mut result = json!({"cost":{"actualUsd":cost.0,"estimatedUsd":cost.1,"unknownAttempts":cost.2},"asOf":now.to_rfc3339(),"windowStart":DateTime::from_timestamp_millis(start).unwrap().to_rfc3339(),"query":q,"total":total["value"],"samples":total["samples"],"reported":total["reported"],"missing":total["missing"],"missingTime":missing,"provisional":cost.3,"agents":agents,"models":models,"buckets":buckets,"coverage":"partial","unit":match q.metric.as_str(){"tokens"=>"Token","cost"=>"USD",_ if unified=>"条",_=>"次"}});
        if unified {
            result["sourceCounts"] = json!({"gateway":gateway_count,"native":native_count});
        }
        let empty = (total["samples"] == 0).then_some(0.0);
        result["knownTokens"] = json!(known[0].or(empty));
        result["knownInputTokens"] = json!(known[1].or(empty));
        result["knownOutputTokens"] = json!(known[2].or(empty));
        result["knownCachedInputTokens"] = json!(known[3].or(empty));
        result["cacheRatio"] = json!(known[4]);
        let requests = if q.source == "native" {
            // Only the native analysis projection prefixes its request IDs.
            format!("(SELECT kind,substr(id,length('native-')+1) id FROM {raw_from})")
        } else {
            raw_from.clone()
        };
        self.call_breakdown(q, &requests, start, end, &mut result)?;
        result["modelTokens"] = self.model_tokens(&raw_from, None)?;
        result["providerOptions"] = json!(self.overview_providers(&q.source)?);
        self.remember_analysis(q, now, &full, seconds * 1000, &result)?;
        Ok(result)
    }

    fn call_breakdown(
        &self,
        q: &super::super::OverviewQuery,
        from: &str,
        start: i64,
        end: i64,
        result: &mut Value,
    ) -> Result<(), String> {
        let mut sessions = if q.source == "gateway" {
            // This scope does not load or authorize native contexts.
            format!("SELECT r.family,r.session FROM {from} a JOIN attempts r ON r.logical=a.id")
        } else {
            // An exact link can be the only session evidence for a gateway
            // request when its native response was folded out of the model rows.
            format!(
                "SELECT r.family, coalesce(r.session, CASE WHEN r.linked=1 THEN
                     json_extract(r.value,'$.nativeLinks[0].sessionId') END) session
                 FROM {from} a JOIN current c ON c.kind=a.kind AND c.id=a.id
                 JOIN records r ON r.v=c.v"
            )
        };
        // A provider or gateway filter cannot be attributed to local MCP executions.
        if q.source != "gateway" && q.provider.is_none() && self.native_revision.is_some() {
            let agent = q.agent.as_ref().map_or("1".into(), |a| {
                format!("agent_group_matches({},agent)", quote(a))
            });
            let mcp = format!("overview_mcp WHERE time>={start} AND time<{end} AND {agent}");
            let calls = self
                .db
                .query_row(&format!("SELECT count(*) FROM {mcp}"), [], |r| {
                    sql_count(r, 0)
                })
                .map_err(fail)?;
            result["mcpCalls"] = json!(calls);
            sessions.push_str(&format!(" UNION ALL SELECT family,session FROM {mcp}"));
        }
        let count = self.db.query_row(
            &format!("SELECT count(*) FROM (SELECT DISTINCT family,session FROM ({sessions}) WHERE session<>'')"),
            [],
            |r| sql_count(r, 0),
        ).map_err(fail)?;
        let empty = result["samples"] == 0 && result["mcpCalls"].as_u64().unwrap_or(0) == 0;
        result["sessionCount"] = json!((count > 0 || empty).then_some(count));
        Ok(())
    }

    /// Split a logical retry by routed model, using the same attempt fragments
    /// as the request dashboard. Native rows have already been de-duplicated.
    fn model_tokens(&self, from: &str, provider: Option<&str>) -> Result<Value, String> {
        let dimension =
            provider.map_or_else(|| "modelParts".into(), |id| format!("providerModel:{id}"));
        let rows = aggregates::list(
            &self.db,
            &format!(
                "WITH parts AS (
                SELECT coalesce(f.key,r.model,'模型未知') model_id,
                    CASE WHEN f.stats IS NULL THEN r.tokens
                        ELSE json_extract(f.stats,'$.usage.totalTokens') END tokens
                FROM {from} r
                LEFT JOIN current c ON r.kind='gateway' AND c.kind='gateway' AND c.id=r.id
                LEFT JOIN fragments f ON f.v=c.v AND f.dimension={}
             )
             SELECT json_object('id',model_id,'tokens',sum(CAST(tokens AS REAL)))
             FROM parts WHERE CAST(tokens AS REAL)>0 GROUP BY model_id
             ORDER BY sum(CAST(tokens AS REAL)) DESC,model_id",
                quote(&dimension)
            ),
        )?;
        Ok(Value::Array(rows))
    }

    fn overview_providers(&self, source: &str) -> Result<Vec<Value>, String> {
        let mut options = if source == "native" {
            vec![]
        } else {
            aggregates::list(&self.db,
                "SELECT json_object('id',f.key,'label',min(f.label)) FROM fragments f JOIN current c ON c.v=f.v
                 WHERE f.dimension='providerParts' GROUP BY f.key ORDER BY f.key")?
        };
        if source != "gateway" {
            options.extend(dashboard::native_provider_options(
                &self.db,
                "native_options",
            )?);
        }
        Ok(options)
    }

    fn provider_analysis(
        &self,
        q: &super::super::OverviewQuery,
        now: DateTime<Utc>,
        seconds: i64,
    ) -> Result<Value, String> {
        let end = DateTime::from_timestamp_millis(now.timestamp_millis()).ok_or("统计日期越界")?;
        let start = end - Duration::hours(q.range.into());
        let request = requests::Query {
            source: Some(q.source.clone()),
            agent: q.agent.clone(),
            provider: q.provider.clone(),
            start: Some(start.to_rfc3339()),
            end: Some(end.to_rfc3339()),
            metric: Some(q.metric.clone()),
            dimension: Some(q.dimension.clone()),
            ..Default::default()
        };
        let predicate = dashboard::filter(&request, end, true);
        let gateway = dashboard::base("gateway", &predicate);
        let selected = match q.source.as_str() {
            "unified" => format!(
                "(SELECT * FROM {gateway} UNION ALL SELECT * FROM {})",
                dashboard::native_request_scope(&predicate, true, false)
            ),
            "native" => dashboard::base("native", &predicate),
            _ => gateway,
        };
        let from = dashboard::provider_scope(&selected, &request);
        let summary = aggregates::summary_base(&self.db, &from)?;
        let native = self
            .db
            .query_row(
                &format!("SELECT count(*) FROM {from} WHERE kind='native'"),
                [],
                |r| sql_count(r, 0),
            )
            .map_err(fail)?;
        let all = match q.source.as_str() {
            "native" => "native",
            "gateway" => "gateway",
            _ => "both",
        };
        let full = if all == "both" {
            "(SELECT r.time FROM records r JOIN current c ON c.v=r.v) WHERE 1".into()
        } else {
            format!(
                "(SELECT r.time FROM records r JOIN current c ON c.v=r.v WHERE r.kind={}) WHERE 1",
                quote(all)
            )
        };
        let no_dates = dashboard::filter(&request, end, false);
        let missing_scope = match q.source.as_str() {
            "unified" => format!(
                "(SELECT time FROM {} UNION ALL SELECT time FROM {})",
                dashboard::base("gateway", &no_dates),
                dashboard::native_request_scope(&no_dates, true, false)
            ),
            "native" => dashboard::base("native", &no_dates),
            _ => dashboard::base("gateway", &no_dates),
        };
        let missing_time = self
            .db
            .query_row(
                &format!("SELECT count(*) FROM {missing_scope} WHERE time IS NULL"),
                [],
                |r| sql_count(r, 0),
            )
            .map_err(fail)?;
        let missed = match q.metric.as_str() {
            "tokens" => summary.usage_missing,
            "cost" => self.db.query_row(&format!("SELECT count(*) FROM {from} WHERE json_extract(stats,'$.cost.unknownCalls')>0"),[],|r|sql_count(r,0)).map_err(fail)?,
            _ => 0,
        };
        let amounts = |values: &[crate::provider_cost::MoneyTotal]| {
            values
                .iter()
                .find(|cost| cost.currency == "USD")
                .map(|c| c.amount)
        };
        let metric =
            |value: Option<f64>| value.map(|n| if q.metric == "cost" { n * 1e6 } else { n });
        let mut buckets =
            self.buckets(&from, &request, (start, end, Duration::seconds(seconds)))?;
        let mut groups = self.groups(&from, &request)?;
        if q.metric == "cost" {
            let scale = |row: &mut Value| row["value"] = json!(metric(row["value"].as_f64()));
            for bucket in buckets.as_array_mut().unwrap() {
                scale(bucket);
                for group in bucket["groups"].as_array_mut().unwrap() {
                    scale(group);
                }
            }
            for group in groups.as_array_mut().unwrap() {
                scale(group);
            }
        }
        let empty = (summary.requests == 0).then_some(0);
        let mut result = json!({"query":q,"asOf":end.to_rfc3339(),"windowStart":start.to_rfc3339(),
            "total":metric(summary.metric(&q.metric,"USD")),"missing":missed,"reported":summary.requests.saturating_sub(missed),
            "samples":summary.requests,"missingTime":missing_time,"provisional":summary.provisional,"coverage":"partial",
            "unit":match q.metric.as_str(){"tokens"=>"Token","cost"=>"USD",_ if q.source=="unified"=>"条",_=>"次"},
            "buckets":buckets,"agents":[],"models":[],"providers":[],"providerOptions":self.overview_providers(&q.source)?,
            "knownTokens":summary.usage.total_tokens.or(empty),
            "knownInputTokens":summary.usage.input_tokens.or(empty),
            "knownOutputTokens":summary.usage.output_tokens.or(empty),
            "knownCachedInputTokens":summary.usage.cached_input_tokens.or(empty),
            "cacheRatio":summary.cache_ratio,
            "cost":{"actualUsd":amounts(&summary.cost.actual),"estimatedUsd":amounts(&summary.cost.estimated),"unknownAttempts":summary.cost.unknown_calls}});
        result[match q.dimension.as_str() {
            "agent" => "agents",
            "model" => "models",
            _ => "providers",
        }] = groups;
        self.call_breakdown(
            q,
            &from,
            start.timestamp_millis(),
            end.timestamp_millis(),
            &mut result,
        )?;
        result["modelTokens"] = self.model_tokens(
            &format!("(SELECT kind,id,model,json_extract(stats,'$.usage.totalTokens') tokens FROM {from})"),
            q.provider.as_deref(),
        )?;
        if q.source == "unified" {
            result["sourceCounts"] =
                json!({"gateway":summary.requests.saturating_sub(native),"native":native});
        }
        self.remember_analysis(q, now, &full, seconds * 1000, &result)?;
        Ok(result)
    }
    pub fn timing_stats(
        &self,
        q: &super::super::OverviewQuery,
        now: DateTime<Utc>,
    ) -> Result<Value, String> {
        if let Some(result) = self.cached_timing(q, now)? {
            return Ok(result);
        }
        let start = (now - Duration::hours(q.range.into())).timestamp_millis();
        let end = now.timestamp_millis();
        let a = q
            .agent
            .as_ref()
            .map(|s| format!("agent_matches({},a.family,a.product)", quote(s)))
            .unwrap_or("1".into());
        let from = format!(
            "(SELECT a.raw value FROM attempts a JOIN analyses g ON g.id=a.logical AND g.kind='gateway' WHERE g.attempts=1 AND {a} AND json_extract(a.raw,'$.status')='success' AND g.time>={start} AND g.time<{end})"
        );
        let success: usize = self
            .db
            .query_row(&format!("SELECT count(*) FROM {from}"), [], |r| {
                sql_count(r, 0)
            })
            .map_err(fail)?;
        let (n, p50) = aggregates::percentile(
            &self.db,
            &from,
            "CASE WHEN json_extract(value,'$.ttftMs')>=0 THEN json_extract(value,'$.ttftMs') END",
            50,
        )?;
        let (_, p95) = aggregates::percentile(
            &self.db,
            &from,
            "CASE WHEN json_extract(value,'$.ttftMs')>=0 THEN json_extract(value,'$.ttftMs') END",
            95,
        )?;
        let (s, speed) = aggregates::percentile(
            &self.db,
            &from,
            "CASE WHEN json_extract(value,'$.durationMs')>0 AND json_extract(value,'$.usage.outputTokens') IS NOT NULL THEN json_extract(value,'$.usage.outputTokens')*1000.0/json_extract(value,'$.durationMs') END",
            50,
        )?;
        let group_filter = q
            .agent
            .as_ref()
            .map(|s| format!("agent_group_matches({},agent)", quote(s)))
            .unwrap_or("1".into());
        let retries:usize=self.db.query_row(&format!("SELECT count(*) FROM analyses WHERE kind='gateway' AND attempts>1 AND {group_filter}"),[],|r|sql_count(r,0)).map_err(fail)?;
        let result = json!({"success":success,"ttftSamples":n,"ttftP50Ms":p50,"ttftP95Ms":p95,"throughputSamples":s,"throughputP50":speed,"retryGroupsUnmeasurable":retries});
        self.remember_timing(q, now, &result)?;
        Ok(result)
    }
}
