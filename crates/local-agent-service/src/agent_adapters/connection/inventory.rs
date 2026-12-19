//! The original stores remain authoritative. Never copy a credential, grant,
//! environment value, endpoint or backup into the migration view.
use super::*;

fn inventory(state: &AppState) -> Result<Value, ConfigError> {
    let manager = state.providers.lock().map_err(|_| unavailable())?;
    let store = state.store.lock().map_err(|_| unavailable())?;
    let scope = store.database_id()?;
    let mut records = std::collections::BTreeMap::new();
    let mut incomplete = vec![];
    let mut record = |domain: &str, id: &str, agent: Option<&str>, status: &str| {
        let key = files::hash(format!("{scope}\0{domain}\0{id}").as_bytes());
        records.insert(
            key.clone(),
            json!({"key":key,"source":domain,"agentId":agent,"state":status}),
        );
    };
    let status = manager.status()?;
    let services = store
        .model_service_binding_ids()?
        .into_iter()
        .collect::<std::collections::HashSet<_>>();
    for config in &status.configs {
        let managed = config.error.is_none()
            && status.transactions.iter().any(|t| {
                t.agent_id == config.agent_id
                    && t.before.path == config.path
                    && t.state == "applied"
                    && t.routing.as_ref().is_some_and(|route| {
                        config.endpoint.as_deref().is_some_and(|value| {
                            value == route.local_endpoint
                                || value.strip_suffix("/v1") == Some(&route.local_endpoint)
                        })
                    })
            });
        let (source, classification) = if config.error.is_some() {
            ("unknownConfig", "needsReview")
        } else if managed {
            ("nativeConfig", "managed")
        } else if config.mode == "native" || config.endpoint.is_none() {
            ("nativeLogin", "historical")
        } else {
            ("externalConfig", "needsAuthorization")
        };
        record(source, &config.path, Some(&config.agent_id), classification);
    }
    for lease in store.dynamic_lease_summary()? {
        record(
            "lease",
            &format!("{}:{}", lease.binding_id, lease.route_version_id),
            None,
            "historical",
        );
    }
    for t in &status.transactions {
        record(
            "transaction",
            &t.id,
            Some(&t.agent_id),
            match t.state.as_str() {
                "pending" => "pending",
                "applied" | "cancelled" | "restored" => "historical",
                _ => "needsReview",
            },
        );
    }
    let protocol = manager.local_token_protocol(&store)?;
    store.visit_local_token_receipts(&scope, &protocol.namespace_id, |id, agent, state| {
        record(
            "localToken",
            id,
            agent,
            match state {
                "pending" => "pending",
                "committed" | "cancelled" => "historical",
                _ => "needsReview",
            },
        );
    })?;
    state.gateway.visit_routes(|id, agent, member| {
        let applied = status.configs.iter().any(|c| {
            c.agent_id == agent
                && c.error.is_none()
                && c.endpoint
                    .as_ref()
                    .is_some_and(|url| url.split('/').any(|s| s == id))
        });
        record(
            if member { "member" } else { "fixed" },
            id,
            Some(agent),
            if applied { "managed" } else { "needsReview" },
        );
    })?;
    let mut bridges = vec![];
    for b in store.dynamic_bindings()? {
        if local_agent_core::routing::agent_connection_digest(&b.agent_id, &b.scope).is_some() {
            bridges.push(b);
            continue;
        }
        use lifecycle::Lifecycle::*;
        let classification = match lifecycle::classify(state, &status, &b) {
            Managed => "managed",
            Archived => "archived",
            Referenced => "referenced",
            Pending => "pending",
            CleanupPending => "cleanupPending",
            NeedsReview => "needsReview",
        };
        record(
            if services.contains(&b.id) {
                "service"
            } else {
                "dynamic"
            },
            &b.id,
            Some(&b.agent_id),
            classification,
        );
    }
    store.visit_binding_retirements(|id, agent, source, cleaned| {
        record(
            source,
            id,
            Some(agent),
            if cleaned { "retired" } else { "cleanupPending" },
        );
    })?;
    for c in store.dynamic_changes()? {
        record(
            "change",
            &c.id,
            None,
            match c.state.as_str() {
                "pending" | "prepared" => "pending",
                "published" | "applied" | "cancelled" | "restored" => "historical",
                _ => "needsReview",
            },
        );
    }
    for b in store.chat_bindings()? {
        record(
            "local",
            &b.binding_id,
            None,
            if b.revoked { "historical" } else { "managed" },
        );
    }
    for o in store.chat_operation_history()? {
        record(
            "localReceipt",
            &o.operation_id,
            None,
            if matches!(
                o.state,
                local_agent_core::routing::chat::OperationState::Pending
            ) {
                "pending"
            } else {
                "historical"
            },
        );
    }
    drop(store);
    drop(manager);
    if state
        .gateway
        .visit_legacy_bindings(|old, id| {
            record(
                "legacyGateway",
                &format!("{old}/{id}"),
                Some("opencode"),
                "managed",
            )
        })
        .is_err()
    {
        incomplete.push("legacyGateway");
    }
    if crate::agent_connections::visit_reviews(state, |id, agent, status| {
        record("bridgeReview", id, Some(agent), status)
    })
    .is_err()
    {
        incomplete.push("bridgeReview");
    }
    for b in bridges {
        record(
            "bridge",
            &b.id,
            Some(&b.agent_id),
            if crate::agent_connections::binding_authorized(&state.plugins, &b) {
                "needsReview"
            } else {
                "needsAuthorization"
            },
        );
    }
    for b in state.observation.statuses() {
        record(
            "launcher",
            &b.agent_id,
            Some(&b.agent_id),
            if b.enabled { "managed" } else { "historical" },
        );
    }
    if state
        .gateway
        .lan
        .visit_clients(&scope, |domain, id, s| record(domain, id, None, s))
        .is_err()
    {
        incomplete.push("lan");
    }
    if state
        .plugins
        .visit_config_plans(|id, s| {
            record(
                "jsonFile",
                id,
                None,
                match s {
                    "prepared" => "pending",
                    "restored" | "discarded" => "historical",
                    _ => "needsReview",
                },
            )
        })
        .is_err()
    {
        incomplete.push("jsonFile");
    }
    Ok(
        json!({"schemaVersion":1,"storeId":scope,"total":records.len(),"incompleteSources":incomplete,"records":records.into_values().collect::<Vec<_>>()}),
    )
}

pub(crate) async fn get(State(state): State<AppState>) -> ApiResult {
    crate::blocking::run(move || inventory(&state))
        .await
        .map_err(|e| providers::error(crate::blocking::config_error(e)))?
        .map(Json)
        .map_err(providers::error)
}
