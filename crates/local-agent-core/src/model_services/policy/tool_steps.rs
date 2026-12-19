//! Resume only a complete client-side tool exchange on the current, trusted
//! turn. The original candidate set and policy never come from a new publication.
use super::{AccountAffinity, Dispatch, error, finish_dispatch};
use crate::{
    Store,
    providers::{ConfigError, fail, files::hash},
    routing::{ALIAS, Selection, Turn},
};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct ToolCursor {
    count: usize,
    digest: String,
}

impl ToolCursor {
    fn advance(previous: Option<&Self>, batches: &[String]) -> Result<Self, ConfigError> {
        let digest = |items: &[String]| hash(items.concat().as_bytes());
        if batches.is_empty()
            || batches.len() > 1024
            || batches
                .iter()
                .any(|s| s.len() != 64 || !s.bytes().all(|b| b.is_ascii_hexdigit()))
            || previous.is_some_and(|p| {
                p.count >= batches.len() || p.digest != digest(&batches[..p.count])
            })
        {
            return fail(
                "tool_step_replayed",
                "这批工具结果已经处理或与原轮次不一致，未重复发送",
            );
        }
        Ok(Self {
            count: batches.len(),
            digest: digest(batches),
        })
    }
}

impl Dispatch {
    pub fn is_tool_step(&self) -> bool {
        self.next_tool.is_some()
    }
}

pub(super) fn update_lease(
    db: &Connection,
    plan: &Dispatch,
    selected: &Selection,
) -> Result<(), ConfigError> {
    let changed = db.execute("UPDATE gateway_route_leases SET version=?4,service_selection=?5 WHERE binding=?1 AND session=?2 AND turn=?3",
        params![plan.binding,plan.session,plan.turn,selected.version.id,serde_json::to_string(&selected.service).map_err(error)?]).map_err(error)?;
    if changed != 1 {
        return fail("conflict", "轮次原路由无法匹配，未发送新目标请求");
    }
    Ok(())
}

impl Store {
    /// Called under the same exclusive turn guard as the initial dispatch.
    pub fn service_tool_dispatch(
        &self,
        binding: &str,
        turn: &Turn,
        selected: &Selection,
        batches: &[String],
    ) -> Result<Option<Dispatch>, ConfigError> {
        let (Some(session), Some(service)) = (turn.session.as_deref(), selected.service.as_ref())
        else {
            return Ok(None);
        };
        if !turn.portable
            || !turn.continuation
            || selected.fresh
            || selected.uncommitted_dispatch.is_some()
            || !matches!(selected.reason.as_str(), "new_session" | "new_user_turn")
            || service.mode != "default"
            || service.requested_alias != ALIAS
            || !service.capabilities.tools
            || service.has_strict_account()
            || !service.nested_route.is_empty()
            || service.fallback_reason.as_deref() == Some("budget_downgraded")
        {
            return Ok(None);
        }
        // A revoked or replaced account is an authorization change, not
        // a transient outage. Let pinned admission report the original denial.
        if let Some(account) = &service.upstream_account
            && self
                .upstream_account_target(&selected.version.provider, account)
                .is_err()
        {
            return Ok(None);
        }
        let tx =
            rusqlite::Transaction::new_unchecked(&self.connection, TransactionBehavior::Immediate)
                .map_err(error)?;
        let raw: Option<String> = tx.query_row(
            "SELECT d.value FROM service_route_dispatch d
             JOIN gateway_route_leases l USING(binding,session,turn)
             JOIN gateway_session_watermarks w USING(binding,session)
             WHERE d.binding=?1 AND d.session=?2 AND d.turn=?3 AND d.state='committed'
             AND w.head_seq=l.seq AND w.archived=0 AND l.trusted=1 AND l.output_validated=1 AND l.version=?4",
            params![binding,session,turn.digest,selected.version.id], |row|row.get(0)).optional().map_err(error)?;
        let Some(raw) = raw else { return Ok(None) };
        let mut plan: Dispatch = serde_json::from_str(&raw).map_err(error)?;
        if plan.binding != binding
            || plan.session != session
            || plan.turn != turn.digest
            || plan.fallback.is_some()
        {
            return fail("conflict", "工具续调与原轮次不一致");
        }
        if !plan.policy.enabled
            || !plan.policy.fallback_on_failure
            || plan
                .policy
                .pool(&service.model_id)
                .is_some_and(|pool| pool.affinity == AccountAffinity::Strict)
        {
            return Ok(None);
        }
        // A stream for which we never saw a successful terminal event cannot
        // authorize a second provider. Never retry a send of unknown outcome.
        let complete: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM service_route_attempts
            WHERE binding=?1 AND session=?2 AND turn=?3 AND route=?4 AND outcome='completed')
            AND NOT EXISTS(SELECT 1 FROM service_route_attempts
            WHERE binding=?1 AND session=?2 AND turn=?3 AND outcome IN ('preparing','pending','committed','outcome_unknown'))",
            params![binding,session,turn.digest,selected.version.id],|r|r.get(0)).map_err(error)?;
        if !complete {
            return fail(
                "dispatch_uncertain",
                "上一段输出尚未确认完成，未重复提交工具结果",
            );
        }
        plan.next_tool = Some(ToolCursor::advance(plan.tool_cursor.as_ref(), batches)?);
        plan.candidates.retain(|c| {
            c.service.as_ref().is_some_and(|s| {
                s.service_version_id == service.service_version_id
                    && s.mode == "default"
                    && s.capabilities.tools
                    && plan
                        .policy
                        .in_fallback_scope(&service.model_id, &s.model_id)
            })
        });
        let Some(pos) = plan.candidates.iter().position(|c| {
            c.version.id == selected.version.id
                && c.service.as_ref().is_some_and(|s| {
                    s.model_id == service.model_id && s.upstream_account == service.upstream_account
                })
        }) else {
            return fail("conflict", "已选模型不在原路由计划内，未迁移工具调用");
        };
        plan.candidates[..=pos].rotate_right(1);
        plan.owner = uuid::Uuid::new_v4().to_string();
        // Keep the original plan on disk. A crash with this pending owner is
        // deliberately not an authorization to resend a batch.
        let changed = tx.execute("UPDATE service_route_dispatch SET owner=?4,state='pending',value=json_set(value,'$.owner',?4)
            WHERE binding=?1 AND session=?2 AND turn=?3 AND state='committed'",
            params![binding,session,turn.digest,plan.owner]).map_err(error)?;
        if changed != 1 {
            return fail("conflict", "工具续调已由另一请求接管");
        }
        tx.commit().map_err(error)?;
        Ok(Some(plan))
    }

    /// Commit the winning route, request outcome and replay cursor together
    /// before exposing any output. No arguments, tool results or replies are stored.
    pub fn service_commit_attempt(
        &self,
        plan: &Dispatch,
        selected: &Selection,
        id: i64,
        status: u16,
        stream: bool,
    ) -> Result<(), ConfigError> {
        let tx = self.connection.unchecked_transaction().map_err(error)?;
        let accepted = (200..300).contains(&status);
        let outcome = if !accepted {
            "rejected"
        } else if stream {
            "committed"
        } else {
            "completed"
        };
        let changed = tx.execute(
            "UPDATE service_route_attempts SET status=?5,outcome=?6
             WHERE id=?1 AND binding=?2 AND session=?3 AND turn=?4 AND outcome='pending' AND route=?7",
            params![id,plan.binding,plan.session,plan.turn,status,outcome,selected.version.id],
        ).map_err(error)?;
        if changed != 1 {
            return fail("conflict", "上游尝试已变化，未提交输出");
        }
        if let Some(cursor) = &plan.next_tool {
            // A locally intercepted duplicate consumes this batch without
            // promoting the replacement model or repeating a tool.
            if accepted {
                update_lease(&tx, plan, selected)?;
            }
            tx.execute("UPDATE service_route_dispatch SET value=json_set(value,'$.tool_cursor',json(?4)) WHERE binding=?1 AND session=?2 AND turn=?3",
              params![plan.binding,plan.session,plan.turn,serde_json::to_string(cursor).map_err(error)?]).map_err(error)?;
        }
        finish_dispatch(&tx, plan, true, false)?;
        tx.commit().map_err(error)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tool_steps_only_extend_the_committed_prefix() {
        let a = hash(b"a");
        let b = hash(b"b");
        let saved = ToolCursor::advance(None, std::slice::from_ref(&a)).unwrap();
        for stale in [
            vec![],
            vec![a.clone()],
            vec![b.clone()],
            vec![b.clone(), a.clone()],
        ] {
            assert!(ToolCursor::advance(Some(&saved), &stale).is_err());
        }
        assert!(ToolCursor::advance(Some(&saved), &[a, b]).is_ok());
    }
}
