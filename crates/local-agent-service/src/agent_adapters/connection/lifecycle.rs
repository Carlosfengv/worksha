//! Native configurations and the original journal remain the source of truth.
//! Derive the archive on every read so a successful restore takes effect at once.
use super::*;
use local_agent_core::{providers::ProviderStatus, routing::Binding};

#[derive(Debug, Copy, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Lifecycle {
    Managed,
    Referenced,
    Pending,
    Archived,
    NeedsReview,
    CleanupPending,
}

pub(crate) fn classify(state: &AppState, status: &ProviderStatus, b: &Binding) -> Lifecycle {
    use Lifecycle::*;
    let Some(config) = status
        .configs
        .iter()
        .find(|c| c.agent_id == b.agent_id && c.path == b.scope && c.error.is_none())
    else {
        return NeedsReview;
    };
    let endpoint = dynamic::configured_endpoint(state, b);
    if config.endpoint.as_ref() == Some(&endpoint) {
        return Managed;
    }
    if config.catalog_endpoints.contains(&endpoint) {
        return Referenced;
    }
    if status.configs.iter().any(|c| {
        c.endpoint
            .iter()
            .chain(&c.catalog_endpoints)
            .any(|v| v.contains(&b.id))
    }) {
        return NeedsReview;
    }
    let mut matches = status
        .transactions
        .iter()
        .filter(|t| t.routing.as_ref().is_some_and(|r| r.id == b.id));
    let Some(t) = matches.next() else {
        return NeedsReview;
    };
    if t.agent_id != b.agent_id || t.before.path != b.scope || matches.next().is_some() {
        return NeedsReview;
    }
    match t.state.as_str() {
        "pending" => Pending,
        "cancelled" if t.local_token_operation.is_some() && t.id == b.id => CleanupPending,
        "applied"
            if status.transactions.iter().any(|next| {
                next.state == "applied"
                    && next.agent_id == b.agent_id
                    && next.before.path == b.scope
                    && (next.restore_of.as_ref() == Some(&t.id)
                        || next.before.endpoint.as_ref() == Some(&endpoint))
            }) =>
        {
            Archived
        }
        _ => NeedsReview,
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Archive {
    store_id: String,
    expected_revision: String,
}

pub(crate) async fn preview_archive(
    State(state): State<AppState>,
    Json(input): Json<Archive>,
) -> ApiResult {
    crate::blocking::run(move || {
        let manager = state.providers.lock().map_err(|_| unavailable())?;
        let store = state.store.lock().map_err(|_| unavailable())?;
        admit(&state, Channel::Dynamic)?;
        check_native("opencode")?;
        if input.store_id != store.database_id()? {
            return Err(changed());
        }
        let t = manager.prepare_opencode_archive(&input.expected_revision, |port, id| {
            crate::gateway::upgrade::detached(&state, &store, &manager, port, id)
        })?;
        Ok(Json(json!(t)))
    })
    .await
    .map_err(|e| providers::error(crate::blocking::config_error(e)))?
    .map_err(providers::error)
}

pub(crate) fn reconcile(state: &AppState) -> Result<(), ConfigError> {
    use local_agent_core::providers::credential_scope::NamespaceState;
    admit(state, Channel::Dynamic)?;
    let manager = state.providers.lock().map_err(|_| unavailable())?;
    let status = manager.status()?;
    let store = state.store.lock().map_err(|_| unavailable())?;
    let mut candidates = store.cancelled_binding_owners()?;
    for t in &status.transactions {
        if t.state != "cancelled" || t.id != t.routing.as_ref().map_or("", |r| &r.id) {
            continue;
        }
        let Some(identity) = &t.local_token_operation else {
            continue;
        };
        if t.id != identity.operation_id {
            continue;
        }
        match store.binding_retirement(&t.id)? {
            Some(true) => continue,
            Some(false) => (),
            None => {
                let Some(b) = store.dynamic_binding(&t.id)? else {
                    continue;
                };
                if classify(state, &status, &b) != Lifecycle::CleanupPending {
                    continue;
                }
            }
        }
        candidates.push(identity.clone());
    }
    if candidates.is_empty() {
        return Ok(());
    }
    let scope = manager.local_token_protocol(&store)?;
    if !matches!(scope.namespace_state, NamespaceState::Active) {
        return Err(unavailable());
    }
    // Only cancelled previews are fenced. A live request defers its own
    // cleanup and never interrupts other bindings.
    let candidates = candidates
        .into_iter()
        .filter_map(|id| {
            let guard = state
                .gateway
                .binding_gate(&id.operation_id)
                .ok()?
                .try_write_owned()
                .ok()?;
            Some((id, guard))
        })
        .collect::<Vec<_>>();
    if candidates.is_empty() {
        return Ok(());
    }
    let observed = state
        .observation
        .observed_bindings()
        .map_err(|_| unavailable())?;
    for (identity, _guard) in candidates {
        if identity.store_id != scope.store_id
            || identity.namespace_id != scope.namespace_id
            || observed.contains(&identity.operation_id)
        {
            continue;
        }
        if let Err(e) = manager.retire_cancelled_preview(&store, &identity) {
            eprintln!("已取消的接入预览暂未完成回收（{}）", e.code);
        }
    }
    Ok(())
}

pub(crate) fn after_cancel(state: &AppState) {
    if let Err(e) = reconcile(state) {
        eprintln!("接入回收将稍后重试（{}）", e.code);
    }
}

pub(crate) async fn run(state: AppState, runtime: crate::runtime::Runtime) {
    loop {
        let current = state.clone();
        let _ = crate::blocking::run(move || reconcile(&current)).await;
        tokio::select! {
            _ = runtime.stopped() => break,
            _ = tokio::time::sleep(std::time::Duration::from_secs(300)) => (),
        }
    }
}
