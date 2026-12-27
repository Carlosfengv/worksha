//! A session view refers to current records. It must never become another
//! store of forgotten excerpts. A receipt alone is not an answer.
use super::*;
use rusqlite::{OptionalExtension, params};

// Keep the latest three distinct tasks in each of the last twelve sessions.
// A repeated hit refreshes one reference. No prompt or excerpt is persisted.
pub(super) fn record(receipts: &mut Vec<automatic::Receipt>, receipt: automatic::Receipt) {
    receipts.retain(|r| {
        r.session != receipt.session || (r.identity == receipt.identity && r.task != receipt.task)
    });
    receipts.push(receipt);
    receipts.reverse();
    let mut counts = HashMap::new();
    receipts.retain(|r| {
        if counts.len() >= 12 && !counts.contains_key(&r.session) {
            return false;
        }
        let count = counts.entry(r.session.clone()).or_insert(0);
        *count += 1;
        *count <= 3
    });
    receipts.reverse();
}

#[derive(Default, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(super) enum Feedback {
    #[default]
    Neutral,
    Helpful,
    Irrelevant,
}

impl Feedback {
    pub fn neutral(&self) -> bool {
        *self == Self::Neutral
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Rating {
    session_id: String,
    id: String,
    revision: u32,
    at: String,
    previous: Feedback,
    token: Option<String>,
    rating: Feedback,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Occurrence {
    session_id: String,
    id: String,
    revision: u32,
    at: String,
    unrelated: bool,
}

fn feedback_source<'a>(ctx: &'a Context<'_>, session: &str) -> Result<&'a Source> {
    let source = ctx
        .sources
        .get(session)
        .filter(|s| !s.temporary)
        .ok_or_else(changed)?;
    let preview = ctx
        .state
        .sessions
        .memory_preview(&[source])
        .map_err(native_error)?;
    if !preview.temporary.is_empty() {
        return Err(changed());
    }
    Ok(source)
}

// An occurrence belongs solely to this receipt. Do not change the grant,
// ranking signals, cached index or saved per-service preferences.
pub(super) fn mark_unrelated(ctx: &Context<'_>, input: Occurrence) -> ApiResult {
    let source = feedback_source(ctx, &input.session_id)?;
    ctx.evidence(&ctx.checked(&input.id, input.revision)?)?;
    ctx.publish(|| {
        let mut rule = automatic::load(ctx.state, &source.project_id)?.ok_or_else(changed)?;
        let receipt = rule
            .receipts
            .iter_mut()
            .rev()
            .find(|r| r.session == source.id && r.identity == source.identity)
            .filter(|r| {
                r.task == input.id
                    && r.revision == input.revision
                    && r.at == input.at
                    && r.unrelated != input.unrelated
            })
            .ok_or_else(changed)?;
        usage(ctx, source, receipt).ok_or_else(changed)?;
        receipt.unrelated = input.unrelated;
        automatic::write(ctx.state, &rule)?;
        json_value(json!({"unrelated":input.unrelated}))
    })
}

// A vote belongs to one displayed receipt, not to arbitrary text supplied by
// the caller. Store neither the query nor a copy of the task.
pub(super) fn rate(ctx: &Context<'_>, input: Rating) -> ApiResult {
    let source = feedback_source(ctx, &input.session_id)?;
    ctx.publish(|| {
        let mut rule = automatic::load(ctx.state, &source.project_id)?.ok_or_else(changed)?;
        let receipt = rule
            .receipts
            .iter()
            .rev()
            .find(|r| r.session == source.id && r.identity == source.identity)
            .filter(|r| {
                r.task == input.id
                    && r.revision == input.revision
                    && r.at == input.at
                    && input.previous != input.rating
            })
            .ok_or_else(changed)?;
        usage(ctx, source, receipt).ok_or_else(changed)?;
        let db = store::open(ctx.state)?;
        let tx = db.unchecked_transaction().map_err(|_| unavailable())?;
        let (previous, token) = saved(&tx, receipt)?;
        if input.previous != previous || input.token != token {
            return Err(changed());
        }
        let version = receipt.version.clone();
        if input.rating.neutral() {
            tx.execute(
                "DELETE FROM task_memory_feedback WHERE task_id=? AND version=?",
                params![input.id, version],
            )
            .map_err(|_| unavailable())?;
        } else {
            tx.execute(
                "INSERT OR REPLACE INTO task_memory_feedback
                (task_id, revision, version, session, identity, helpful, token, rated_at)
                VALUES (?1,?2,?3,?4,?5,?6,?7,?8)",
                params![
                    input.id,
                    input.revision,
                    version,
                    source.id,
                    source.identity,
                    input.rating == Feedback::Helpful,
                    Uuid::new_v4().to_string(),
                    chrono::Utc::now().to_rfc3339()
                ],
            )
            .map_err(|_| unavailable())?;
        }
        // Old versions saved only a transient vote in the receipt. Never
        // promote one implicitly, and don't resurrect it on clear.
        for old in &mut rule.receipts {
            if old.task == input.id && old.revision == input.revision && old.version == version {
                old.feedback = Feedback::Neutral;
            }
        }
        automatic::write(ctx.state, &rule)?;
        tx.commit().map_err(|_| unavailable())?;
        json_value(json!({"feedback":input.rating}))
    })
}

// Never turn an injection into a positive training example by itself. The
// newest explicit vote for this exact task revision and destination wins.
pub(super) fn ratings(
    ctx: &Context<'_>,
    rule: &automatic::Rule,
    version: &str,
) -> Result<HashMap<String, (u32, Feedback)>> {
    let allowed = |session: &str, identity: &str| {
        ctx.sources.get(session).is_some_and(|s| {
            !s.temporary
                && s.identity == identity
                && s.project_id == rule.config.project_id
                && rule.config.agents.contains(&s.agent)
        })
    };
    let mut votes: HashMap<_, _> = rule
        .receipts
        .iter()
        .filter(|r| {
            !r.feedback.neutral() && r.version == version && allowed(&r.session, &r.identity)
        })
        .map(|r| (r.task.clone(), (r.revision, r.feedback)))
        .collect();
    let db = store::open(ctx.state)?;
    let mut stmt=db.prepare("SELECT f.task_id,f.revision,f.session,f.identity,f.helpful
        FROM task_memory_feedback f JOIN task_memory_v1 t ON t.id=f.task_id AND t.revision=f.revision
        WHERE f.version=? AND json_extract(t.document,'$.projectId')=?").map_err(|_|unavailable())?;
    let rows = stmt
        .query_map(params![version, rule.config.project_id], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, u32>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, bool>(4)?,
            ))
        })
        .map_err(|_| unavailable())?;
    for row in rows {
        let (id, rev, session, identity, helpful) = row.map_err(|_| unavailable())?;
        if allowed(&session, &identity) {
            votes.insert(id, (rev, Feedback::from_helpful(helpful)));
        }
    }
    Ok(votes)
}

impl Feedback {
    fn from_helpful(helpful: bool) -> Self {
        if helpful {
            Self::Helpful
        } else {
            Self::Irrelevant
        }
    }
}

fn saved(
    db: &rusqlite::Connection,
    receipt: &automatic::Receipt,
) -> Result<(Feedback, Option<String>)> {
    db.query_row("SELECT helpful,token FROM task_memory_feedback WHERE task_id=? AND revision=? AND version=?",
        params![receipt.task,receipt.revision,receipt.version],
        |r|Ok((Feedback::from_helpful(r.get(0)?),Some(r.get(1)?))))
        .optional().map_err(|_|unavailable()).map(|v|v.unwrap_or((receipt.feedback,None)))
}

pub(super) fn history(ctx: &Context<'_>, task: &Task) -> Result<Vec<Value>> {
    let db = store::open(ctx.state)?;
    let mut stmt = db
        .prepare(
            "SELECT token,helpful,rated_at,version FROM task_memory_feedback
        WHERE task_id=? AND revision=? ORDER BY rated_at DESC",
        )
        .map_err(|_| unavailable())?;
    let rows = stmt
        .query_map(params![task.id, task.revision], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, bool>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
            ))
        })
        .map_err(|_| unavailable())?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(|_| unavailable())?;
    if rows.is_empty() {
        return Ok(vec![]);
    }
    let services = automatic::services(ctx.state)?;
    Ok(rows
        .into_iter()
        .map(|(token, helpful, at, version)| {
            let label = services
                .iter()
                .find(|s| s.version_id == version)
                .map(|s| &s.name);
            json!({"token":token,"rating":Feedback::from_helpful(helpful),"at":at,"service":label})
        })
        .collect())
}

pub(super) fn clear(ctx: &Context<'_>, task: &Task, token: &str) -> ApiResult {
    let count = store::open(ctx.state)?
        .execute(
            "DELETE FROM task_memory_feedback WHERE task_id=? AND revision=? AND token=?",
            params![task.id, task.revision, token],
        )
        .map_err(|_| unavailable())?;
    if count != 1 {
        return Err(changed());
    }
    json_value(json!({"cleared":true}))
}

fn usage(ctx: &Context<'_>, source: &Source, receipt: &automatic::Receipt) -> Option<Value> {
    let (feedback, token) = {
        let db = store::open(ctx.state).ok()?;
        saved(&db, receipt).ok()?
    };
    let task = ctx.checked(&receipt.task, receipt.revision).ok()?;
    let sent = chrono::DateTime::parse_from_rfc3339(&receipt.at).ok()?;
    if task.project_id != source.project_id
        || task.expired_keys(sent.with_timezone(&chrono::Local).date_naive())
            != task.expired_keys(maintenance::today())
    {
        return None;
    }
    if let Some(title) = receipt
        .reason
        .and_then(confidence::Reason::derived)
        .or_else(|| {
            (receipt.reason == Some(confidence::Reason::ProjectFact)).then_some(task.title.as_str())
        })
    {
        // No historical quotes were transmitted. Never reconstruct them as
        // a reference or persist a user's question for this receipt.
        return Some(json!({"id":task.id,"revision":task.revision,"title":title,
            "reason":receipt.reason,"unrelated":receipt.unrelated,"autoUse":task.auto_use,
            "at":receipt.at,"version":receipt.version,"feedback":feedback,"feedbackToken":token,
            "canWithdraw":false,"text":"只附带了本地核对的规则或计算结果，未附历史对话和文件原文。","references":[]}));
    }
    let items = injection::included(&task, &source.id, !receipt.skip_progress);
    if items.is_empty() {
        return None;
    }
    let text = items
        .iter()
        .map(|(e, _)| e.text.as_str())
        .collect::<Vec<_>>()
        .join(" ");
    let references = items
        .into_iter()
        .map(|(e, _)| {
            json!({
                "agent":ctx.sources.get(&e.session_id).map(|s| &s.agent),
                "sessionId":e.session_id, "eventId":e.event_id,
                "text":e.text,"kind":e.kind,"corrected":e.corrected,
            })
        })
        .collect::<Vec<_>>();
    Some(
        json!({"id":task.id,"revision":task.revision,"title":task.title,
        "reason":receipt.reason,"unrelated":receipt.unrelated,"autoUse":task.auto_use,
        "at":receipt.at,"version":receipt.version,"feedback":feedback,"feedbackToken":token,"canWithdraw":task.single_auto_decision(),"text":text,"references":references}),
    )
}

fn changes(ctx: &Context<'_>, source: &Source, keys: &HashSet<&str>) -> Result<Vec<Value>> {
    let day = maintenance::today();
    let mut rows = Vec::new();
    for task in store::tasks_from(ctx.state, Some(&source.id))? {
        if task.project_id != source.project_id || !ctx.visible(&task) {
            continue;
        }
        let entries: Vec<_> = task
            .entries
            .iter()
            .filter(|e| {
                e.session_id == source.id
                    && e.author == "用户"
                    && keys.contains(e.key.as_str())
                    && !task.expired(e, day)
            })
            .collect();
        let Some(entry) = entries.last() else {
            continue;
        };
        let previous = if task.review == Some(decisions::Review::Conflict) {
            decisions::previous(ctx, &task)?.and_then(|old| {
                old.entries
                    .iter()
                    .rev()
                    .find(|e| e.author == "用户" && !old.expired(e, day))
                    .map(|e| e.text.clone())
            })
        } else {
            None
        };
        rows.push(json!({
            "id":task.id,"revision":task.revision,"title":task.title,"at":task.updated_at,
            "text":entry.text,"eventId":entry.event_id,"automatic":task.automatic,"autoUse":task.auto_use,
            "entries":entries.iter().map(|e| json!({"eventId":e.event_id,"text":e.text,
                "kind":e.kind,"corrected":e.corrected})).collect::<Vec<_>>(),
            "review":task.review,"savedVia":task.saved_via,"previous":previous,"canWithdraw":task.single_auto_decision(),
        }));
        if rows.len() == 3 {
            break;
        }
    }
    Ok(rows)
}

pub(super) fn session(ctx: &Context<'_>, owner: Option<[u8; 32]>, id: &str) -> Result<Value> {
    let source = ctx.sources.get(id).ok_or_else(changed)?;
    let project = &source.project_id;
    let initial = automatic::load(ctx.state, project)?;
    let grant = ctx
        .state
        .readonly
        .memory_automation
        .grant(project)
        .filter(|g| {
            g.owner == owner
                && initial.as_ref().is_some_and(|rule| {
                    rule.id == g.id
                        && rule.receipts.iter().any(|r| {
                            r.session == source.id
                                && r.identity == source.identity
                                && r.calculation.is_some()
                        })
                })
        });
    let current = grant
        .as_ref()
        .and_then(|g| automatic::current(ctx, project, g).ok());
    let (preview, messages) = if current.is_some() {
        ctx.state
            .sessions
            .memory_activity(source)
            .map_err(native_error)?
    } else {
        (
            ctx.state
                .sessions
                .memory_review(source)
                .map_err(native_error)?,
            vec![],
        )
    };
    if source.temporary || !preview.temporary.is_empty() {
        return Ok(
            json!({"source":source,"temporary":true,"command":null,"usage":null,"changes":[]}),
        );
    }
    let keys = preview.candidates.iter().map(|c| c.key.as_str()).collect();
    // Verify the native evidence before acquiring the publication lock. A
    // concurrent replacement cannot reuse verification of another revision.
    let mut verified = HashSet::new();
    let mut checks = HashMap::new();
    if let Some(rule) = &initial {
        for r in rule
            .receipts
            .iter()
            .rev()
            .filter(|r| r.session == source.id && r.identity == source.identity)
            .take(3)
        {
            if let Ok(task) = ctx.checked(&r.task, r.revision)
                && task.project_id == source.project_id
            {
                if r.reason.and_then(confidence::Reason::derived).is_some() {
                    // Derived attachments carry no historical excerpts. Recheck
                    // their project snapshots and file fingerprints instead.
                    if let Some(live) = &current
                        && r.calculation.is_some()
                        && let Some(result) =
                            injection::conditions::check(ctx, source, live, r, &task, &messages)
                    {
                        checks.insert(
                            (task.id.clone(), r.at.clone(), r.calculation.clone()),
                            result,
                        );
                    }
                } else if ctx.evidence(&task).is_err() {
                    continue;
                } else if let Some(live) = &current
                    && r.calculation.is_some()
                    && let Some(result) =
                        injection::check_evidence(ctx, source, live, r, &task, &messages)
                {
                    checks.insert(
                        (task.id.clone(), r.at.clone(), r.calculation.clone()),
                        result,
                    );
                }
                verified.insert((task.id, task.revision));
            }
        }
    }
    // The native read is outside the lock. Build all three sections from one
    // revision of the store and fence visibility and temporary opt-outs.
    ctx.publish(|| {
        let rule = automatic::load(ctx.state, project)?;
        if !checks.is_empty() && !grant.as_ref().is_some_and(|g| {
            automatic::current(ctx, project, g).is_ok_and(|now| current.as_ref().is_some_and(|before| before.change == now.change))
        }) {
            checks.clear();
        }
        let mut receipts = rule.iter().flat_map(|r| r.receipts.iter().rev())
            .filter(|r| r.session == source.id && r.identity == source.identity)
            .take(3)
            .map(|r| {
                if !verified.contains(&(r.task.clone(), r.revision)) {
                    return None;
                }
                let mut item = usage(ctx, source, r)?;
                if let Some(result) = checks.remove(&(r.task.clone(),r.at.clone(),r.calculation.clone())) {
                    item["answerCheck"] = result;
                } else if r.reason.and_then(confidence::Reason::derived).is_some() {
                    item["answerCheck"] = if r.calculation.is_none() {
                            json!({"status":"legacy"})
                        } else { json!({"status":"stale"}) };
                }
                Some(item)
            });
        // Never promote a historical attachment to the latest feedback target.
        let latest = receipts.next().flatten();
        let earlier: Vec<_> = receipts.flatten().collect();
        let (command,pending) = commands::session_result(ctx,source,owner,&preview)?;
        Ok(
            json!({"source":source,"temporary":false,"usage":latest,"earlier":earlier,"command":command,
            "pending":pending,"changes":changes(ctx, source, &keys)?}),
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn receipts_bound_history_and_never_infer_reasons_for_legacy_rows() {
        let hit = |session: usize, task: usize| -> automatic::Receipt {
            serde_json::from_value(json!({
                "task":task.to_string(),"revision":1,"session":session.to_string(),
                "identity":"one","at":"2026-12-14T10:00:00Z","version":"service"
            }))
            .unwrap()
        };
        let mut rows = Vec::new();
        for session in 0..13 {
            for task in 0..4 {
                record(&mut rows, hit(session, task));
            }
        }
        assert_eq!(rows.len(), 36);
        assert!(
            rows.iter()
                .all(|r| r.session != "0" && r.task != "0" && r.reason.is_none())
        );
        let mut next = hit(12, 1);
        next.reason = Some(confidence::Reason::Resume);
        record(&mut rows, next);
        assert_eq!(rows.len(), 36);
        assert_eq!(
            serde_json::to_value(rows.last().unwrap()).unwrap()["reason"],
            "resume"
        );
        let mut other = hit(12, 4);
        other.identity = "other".into();
        record(&mut rows, other);
        assert_eq!(rows.iter().filter(|r| r.session == "12").count(), 1);
    }
}
