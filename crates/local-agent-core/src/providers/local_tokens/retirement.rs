//! A cancelled configuration preview is not a cancellation of the original
//! token operation. Preserve its immutable receipt, but permanently retire the
//! unused route before deleting anything from the external vault.
use super::*;
use crate::providers::{Transaction, credential_operations, fingerprint, select_model};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};

fn db(_: rusqlite::Error) -> ConfigError {
    corrupt()
}

impl Store {
    /// Failure between saving the owner and writing the preview can also
    /// leave a route. Only an explicit cancellation makes it eligible.
    pub fn cancelled_binding_owners(&self) -> Result<Vec<IdentityV3>, ConfigError> {
        let mut stmt=self.connection.prepare(
            "SELECT value FROM local_token_owners o
             LEFT JOIN gateway_binding_retirements r ON r.binding=o.operation_id
             WHERE o.state='cancelled' AND coalesce(r.cleaned,0)=0
             AND (r.binding IS NOT NULL OR EXISTS(SELECT 1 FROM gateway_bindings WHERE id=o.operation_id))"
        ).map_err(db)?;
        let ids = stmt.query_map([], |r| r.get::<_, String>(0)).map_err(db)?;
        ids.map(|row| {
            let value: Stored = serde_json::from_str(&row.map_err(db)?).map_err(|_| corrupt())?;
            Ok(value.operation.request.identity)
        })
        .collect()
    }

    pub fn binding_retirement(&self, id: &str) -> Result<Option<bool>, ConfigError> {
        self.connection
            .query_row(
                "SELECT cleaned FROM gateway_binding_retirements WHERE binding=?1",
                [id],
                |r| r.get(0),
            )
            .optional()
            .map_err(db)
    }

    pub fn visit_binding_retirements(
        &self,
        mut visit: impl FnMut(&str, &str, &str, bool),
    ) -> Result<(), ConfigError> {
        let mut stmt = self
            .connection
            .prepare("SELECT binding,agent,source,cleaned FROM gateway_binding_retirements")
            .map_err(db)?;
        let mut rows = stmt.query([]).map_err(db)?;
        while let Some(row) = rows.next().map_err(db)? {
            visit(
                &row.get::<_, String>(0).map_err(db)?,
                &row.get::<_, String>(1).map_err(db)?,
                &row.get::<_, String>(2).map_err(db)?,
                row.get(3).map_err(db)?,
            );
        }
        Ok(())
    }
}

fn mentions(bytes: &[u8], id: &str) -> bool {
    bytes.windows(id.len()).any(|chunk| chunk == id.as_bytes())
}

fn authorized(t: &Transaction, op: &Operation) -> bool {
    let req = &op.request;
    t.state == "cancelled"
        && t.applied_at.is_none()
        && t.restore_of.is_none()
        && t.error.is_none()
        && t.id == op.owner_id
        && t.routing.as_ref().is_some_and(|route| route.id == t.id)
        && t.agent_id == req.agent_id
        && t.before.path == req.configuration_path
        && t.before.revision.as_deref().unwrap_or("absent") == req.expected_revision
        && t.local_token_operation.as_ref() == Some(&req.identity)
        && op.status == Status::Committed
        && op.owner_saved
        && op.preview_id.as_deref() == Some(&t.id)
        && !req.purpose.uses_fixed_route()
        && t.provider.as_ref().is_some_and(|p| {
            select_model(p, Some(&req.provider.model))
                .is_ok_and(|p| fingerprint(&p) == fingerprint(&req.provider))
        })
}

// Foreign keys protect leases, budgets, target versions and change receipts.
// Also check the historical tables that deliberately outlive a binding.
fn unused(tx: &Connection, op: &Operation) -> Result<bool, ConfigError> {
    let id = &op.owner_id;
    let Some(binding) = crate::routing::binding(tx, id)? else {
        return Ok(false);
    };
    if binding.generation != "1"
        || binding.agent_id != op.request.agent_id
        || binding.scope != op.request.configuration_path
        || binding.credential_ref != op.credential_ref
        || fingerprint(&binding.target.provider) != fingerprint(&op.request.provider)
    {
        return Ok(false);
    }
    let matching = match (
        &op.request.service,
        crate::model_services::attachment(tx, id)?,
    ) {
        (Some(s), Some(a)) => {
            s.id == a.service_id
                && s.version_id == a.installed.version_id
                && s.revision == a.installed.revision
                && !a.is_single_alias()
        }
        (None, None) => op.request.purpose == Purpose::DynamicBinding,
        _ => false,
    };
    if !matching {
        return Ok(false);
    }
    tx.query_row(
        "SELECT (SELECT count(*) FROM gateway_route_versions WHERE binding=?1)=1
        AND NOT EXISTS(SELECT 1 FROM gateway_route_changes WHERE binding=?1)
        AND NOT EXISTS(SELECT 1 FROM gateway_route_leases WHERE binding=?1)
        AND NOT EXISTS(SELECT 1 FROM model_service_route_receipts WHERE binding=?1)
        AND NOT EXISTS(SELECT 1 FROM model_service_targets WHERE binding=?1)
        AND NOT EXISTS(SELECT 1 FROM gateway_session_watermarks WHERE binding=?1)
        AND NOT EXISTS(SELECT 1 FROM gateway_dispatch_sequences WHERE binding=?1)
        AND NOT EXISTS(SELECT 1 FROM service_route_dispatch WHERE binding=?1)
        AND NOT EXISTS(SELECT 1 FROM service_route_attempts WHERE binding=?1)
        AND NOT EXISTS(SELECT 1 FROM service_route_intents WHERE binding=?1)
        AND NOT EXISTS(SELECT 1 FROM service_route_notices WHERE binding=?1)
        AND NOT EXISTS(SELECT 1 FROM agent_budget_settings WHERE binding=?1)
        AND NOT EXISTS(SELECT 1 FROM agent_budget_reservations WHERE binding=?1)
        AND NOT EXISTS(SELECT 1 FROM agent_budget_policies WHERE binding=?1)
        AND NOT EXISTS(SELECT 1 FROM iam_member_routes WHERE binding_id=?1)",
        [id],
        |r| r.get(0),
    )
    .map_err(db)
}

fn unique(tx: &Connection, op: &Operation) -> Result<bool, ConfigError> {
    tx.query_row("SELECT NOT EXISTS(SELECT 1 FROM gateway_bindings WHERE credential=?1 AND id<>?2)
        AND NOT EXISTS(SELECT 1 FROM local_token_owners WHERE operation_id<>?2 AND instr(value,?1)>0)
        AND NOT EXISTS(SELECT 1 FROM providers WHERE instr(value,?1)>0)
        AND NOT EXISTS(SELECT 1 FROM gateway_route_versions WHERE instr(value,?1)>0)
        AND NOT EXISTS(SELECT 1 FROM model_service_versions WHERE instr(value,?1)>0)",
        params![op.credential_ref,op.owner_id], |r|r.get(0)).map_err(db)
}

impl ProviderManager {
    /// Caller serializes against gateway admission and checks both live and durable observations.
    /// No operation ID, vault account, path or route is taken from user input.
    pub fn retire_cancelled_preview(
        &self,
        store: &Store,
        identity: &IdentityV3,
    ) -> Result<bool, ConfigError> {
        let session = self.resume_local_token(store, identity)?;
        let op = session.operation();
        let id = &identity.operation_id;
        if op.request.purpose.uses_fixed_route() {
            return Ok(false);
        }
        let _lock = self.lock()?;
        let journal = self.journal()?;
        let mut rows = journal.transactions.iter().filter(|t| t.id == *id);
        let agent = &op.request.agent_id;
        let preview = rows.next();
        let interrupted =
            op.status == Status::Cancelled && op.preview_id.is_none() && op.owner_saved;
        if !preview.map_or(interrupted, |t| authorized(t, op))
            || rows.next().is_some()
            || journal.transactions.iter().any(|other| {
                other
                    .before
                    .endpoint
                    .as_ref()
                    .is_some_and(|e| e.contains(id))
                    || (other.id != *id
                        && (other.routing.as_ref().is_some_and(|r| r.id == *id)
                            || other.restore_of.as_ref() == Some(id)
                            || other.local_token_operation.as_ref() == Some(identity)
                            || (other.agent_id == *agent
                                && matches!(other.state.as_str(), "applying" | "conflict"))))
            })
        {
            return Ok(false);
        }
        let path = self.adapters.resolve(agent)?.path(&self.home)?;
        if path.to_string_lossy() != op.request.configuration_path
            || files::hash(path.as_os_str().as_encoded_bytes())
                != op.request.configuration_path_hash
        {
            return Ok(false);
        }
        let config = self.inspect_target(agent, &path);
        if config.error.is_some()
            || (interrupted && config.revision.as_ref() != Some(&op.request.expected_revision))
            || config
                .endpoint
                .iter()
                .chain(&config.catalog_endpoints)
                .any(|e| e.contains(id))
            || files::read(&path)?
                .bytes
                .as_deref()
                .is_some_and(|v| mentions(v, id))
        {
            return Ok(false);
        }
        if agent == "opencode" {
            for name in super::super::opencode_config::FILES {
                let snapshot = files::read(&path.with_file_name(name))?;
                let parsed = super::super::opencode_config::parse(snapshot.bytes.as_deref())?;
                if encoded(&parsed)?.contains(id) {
                    return Ok(false);
                }
            }
        }
        if preview.is_some() {
            let plan = self.plan(id)?;
            if !plan.after.as_deref().is_some_and(|v| mentions(v, id))
                || plan.before.as_deref().is_some_and(|v| mentions(v, id))
            {
                return Ok(false);
            }
        } else if files::read_protected(&self.plan_path(id)?)?.bytes.is_some() {
            // A plan without a journal entry is ambiguous. Preserve it for review.
            return Ok(false);
        }

        let staged = store.binding_retirement(id)?;
        if staged == Some(true) {
            return Ok(true);
        }
        let status = session.check_credential()?.ok_or_else(corrupt)?;
        let ready = status.status == credential_operations::Status::Ready
            && status.receipt.as_ref().is_some_and(|r| {
                r.operation_id == *id
                    && r.credential_ref == op.credential_ref
                    && r.credential_label == op.request.purpose.label()
            });
        if !(ready
            || staged == Some(false) && status.status == credential_operations::Status::Removed)
        {
            return Ok(false);
        }
        {
            let tx = rusqlite::Transaction::new_unchecked(
                &store.connection,
                TransactionBehavior::Immediate,
            )
            .map_err(db)?;
            let saved = storage::load(&tx, identity)?.ok_or_else(corrupt)?;
            if encoded(&saved)? != encoded(&session.stored)? || !unique(&tx, op)? {
                return Ok(false);
            }
            if staged.is_none() {
                if !unused(&tx, op)? {
                    return Ok(false);
                }
                let source = if op.request.service.is_some() {
                    "service"
                } else {
                    "dynamic"
                };
                if tx.execute("INSERT INTO gateway_binding_retirements(binding,agent,source,retired_at) VALUES(?1,?2,?3,?4)",
                        params![id,agent,source,chrono::Utc::now().to_rfc3339()]).map_err(db)? != 1
                    || tx.execute("DELETE FROM model_service_bindings WHERE binding=?1",[id]).map_err(db)? != usize::from(op.request.service.is_some())
                    || tx.execute("DELETE FROM gateway_bindings WHERE id=?1",[id]).map_err(db)? != 1
                    || tx.execute("DELETE FROM gateway_route_versions WHERE binding=?1",[id]).map_err(db)? != 1 {
                    return Err(corrupt());
                }
            }
            if !tx.query_row("SELECT EXISTS(SELECT 1 FROM gateway_binding_retirements WHERE binding=?1 AND agent=?2 AND cleaned=0)
                AND NOT EXISTS(SELECT 1 FROM gateway_bindings WHERE id=?1 OR credential=?3)
                AND NOT EXISTS(SELECT 1 FROM gateway_route_versions WHERE binding=?1)
                AND NOT EXISTS(SELECT 1 FROM model_service_bindings WHERE binding=?1)",
                params![id,agent,op.credential_ref],|r|r.get::<_,bool>(0)).map_err(db)? { return Err(corrupt()); }
            tx.commit().map_err(db)?;
        }
        // Crash between these operations is recoverable. A missing account only
        // counts as success when the committed retirement already exists.
        if ready {
            self.vault.delete(&op.credential_ref)?;
        }
        if !matches!(self.vault.get(&op.credential_ref), Err(e) if e.code=="credential_not_found") {
            return Err(unknown());
        }
        let tx =
            rusqlite::Transaction::new_unchecked(&store.connection, TransactionBehavior::Immediate)
                .map_err(db)?;
        let mut saved = storage::load(&tx, identity)?.ok_or_else(corrupt)?;
        if encoded(&saved)? != encoded(&session.stored)? ||
            tx.execute("UPDATE gateway_binding_retirements SET cleaned=1 WHERE binding=?1 AND cleaned=0",[id]).map_err(db)? != 1 {
            return Err(corrupt());
        }
        saved.protected_token = None;
        storage::write(&tx, &saved, false)?;
        tx.commit().map_err(db)?;
        Ok(true)
    }
}
