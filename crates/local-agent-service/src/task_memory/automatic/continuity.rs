//! Durable consent is separate from a live grant. Reissue the latter only
//! after the current desktop owner, source catalog and published route agree.
use super::*;

#[derive(Default)]
pub(super) struct Restorer {
    owner: Mutex<Option<[u8; 32]>>,
    login: Notify,
}

impl Automation {
    // The foreground has already discovered an eligible project. Wake the
    // existing worker; the caller cannot confer a grant or set its owner.
    pub(in crate::task_memory) fn request_restore(&self) {
        self.renewal.login.notify_one();
    }

    pub(crate) fn owner_signed_in(&self, digest: [u8; 32]) {
        if let Ok(mut owner) = self.renewal.owner.lock() {
            *owner = Some(digest);
            self.renewal.login.notify_one();
        }
    }
}

// A revoke followed by re-enabling the same source must still revoke the old
// consent after restart. These fences commit with the underlying state change.
const FENCES: &str = "
CREATE TRIGGER IF NOT EXISTS memory_hide AFTER INSERT ON hidden_projects BEGIN
    DELETE FROM task_memory_continuity WHERE project=NEW.id;
END;
CREATE TRIGGER IF NOT EXISTS memory_source_insert AFTER INSERT ON native_sources
WHEN NEW.enabled=0 BEGIN
    DELETE FROM task_memory_continuity WHERE project IN (
        SELECT r.project FROM task_memory_rules r, json_each(r.document,'$.config.agents') a
        WHERE a.value=NEW.agent_id);
END;
CREATE TRIGGER IF NOT EXISTS memory_source_update AFTER UPDATE OF enabled ON native_sources
WHEN NEW.enabled=0 BEGIN
    DELETE FROM task_memory_continuity WHERE project IN (
        SELECT r.project FROM task_memory_rules r, json_each(r.document,'$.config.agents') a
        WHERE a.value=NEW.agent_id);
END;
CREATE TRIGGER IF NOT EXISTS memory_plugin_change AFTER UPDATE ON builtin_plugin_composition BEGIN
    DELETE FROM task_memory_continuity WHERE EXISTS (
        SELECT 1 FROM json_each(plugins) p
        WHERE p.value IN (SELECT value FROM json_each(NEW.value,'$.composition.disabledPluginIds'))
          OR (p.value IN (SELECT value FROM json_each(OLD.opted_in))
             AND p.value NOT IN (SELECT value FROM json_each(NEW.opted_in))));
END;
CREATE TRIGGER IF NOT EXISTS memory_binding_removed AFTER DELETE ON model_service_bindings BEGIN
    DELETE FROM task_memory_continuity WHERE project IN (
        SELECT r.project FROM task_memory_rules r
        WHERE json_extract(r.document,'$.config.organizer')=OLD.version
        OR json_extract(r.document,'$.config.recipients[0]')=OLD.version);
END;
CREATE TRIGGER IF NOT EXISTS memory_binding_changed AFTER UPDATE OF version ON model_service_bindings
WHEN OLD.version<>NEW.version BEGIN
    DELETE FROM task_memory_continuity WHERE project IN (
        SELECT r.project FROM task_memory_rules r
        WHERE json_extract(r.document,'$.config.organizer')=OLD.version
        OR json_extract(r.document,'$.config.recipients[0]')=OLD.version);
END;";

fn plugins(state: &AppState, config: &Config) -> Result<Vec<&'static str>> {
    let mut ids = vec![PLUGIN, "builtin.model-services"];
    for agent in &config.agents {
        ids.push(state.sessions.source_plugin_id(agent).ok_or_else(changed)?);
    }
    Ok(ids)
}

pub(super) fn stamp(state: &AppState, rule: &Rule, owner: Option<[u8; 32]>) -> Result<String> {
    let principal = crate::iam::memory_principal(state, owner)?;
    let store = state.store.lock().map_err(|_| unavailable())?;
    let binding = json!([
        "project-consent-v1",
        store.database_id().map_err(|_| unavailable())?,
        principal,
        rule.id,
        rule.config,
        plugins(state, &rule.config)?
    ]);
    Ok(format!("{:x}", Sha256::digest(binding.to_string())))
}

pub(super) fn remove(tx: &rusqlite::Transaction<'_>, project: &str) -> Result<()> {
    tx.execute(
        "DELETE FROM task_memory_continuity WHERE project=?",
        [project],
    )
    .map_err(|_| unavailable())?;
    Ok(())
}

pub(super) fn replace(
    ctx: &Context<'_>,
    tx: &rusqlite::Transaction<'_>,
    rule: &Rule,
    owner: Option<[u8; 32]>,
    persistent: bool,
) -> Result<()> {
    remove(tx, &rule.config.project_id)?;
    if persistent {
        let fingerprint = stamp(ctx.state, rule, owner)?;
        let ids = plugins(ctx.state, &rule.config)?;
        tx.execute_batch(FENCES).map_err(|_| unavailable())?;
        tx.execute(
            "INSERT INTO task_memory_continuity(project,rule_id,stamp,plugins) VALUES(?,?,?,?)",
            params![
                rule.config.project_id,
                rule.id,
                fingerprint,
                json!(ids).to_string()
            ],
        )
        .map_err(|_| unavailable())?;
    }
    Ok(())
}

pub(super) fn recorded(state: &AppState, project: &str, rule: &str) -> Result<bool> {
    store::open(state)?
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM task_memory_continuity WHERE project=? AND rule_id=?)",
            params![project, rule],
            |row| row.get(0),
        )
        .map_err(|_| unavailable())
}

fn restore(state: &AppState, owner: Option<[u8; 32]>) -> Result<bool> {
    let runtime = &state.readonly.memory_automation;
    let pending = {
        let db = store::open(state)?;
        let mut stmt = db
            .prepare("SELECT project,rule_id,stamp FROM task_memory_continuity")
            .map_err(|_| unavailable())?;
        stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
            ))
        })
        .map_err(|_| unavailable())?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(|_| unavailable())?
    };
    if pending.is_empty() {
        return Ok(false);
    }
    let ctx = Context::open(state, None)?;
    let mut waiting = false;
    for (project, id, fingerprint) in pending {
        if runtime.grant(&project).is_some_and(|g| g.owner == owner) {
            continue;
        }
        // Scans publish independently. Never replace a missing project with
        // the latest visible one, or infer a wider set of agents on startup.
        if !ctx
            .sources
            .values()
            .any(|s| !s.temporary && s.project_id == project)
        {
            waiting = true;
            continue;
        }
        ctx.publish(|| {
            let Some(rule) =
                load(state, &project)?.filter(|r| r.id == id && r.config.project_id == project)
            else {
                return Ok(());
            };
            if !recorded(state, &project, &id)? || stamp(state, &rule, owner)? != fingerprint {
                return Ok(());
            }
            let allowed = allowed_agents(state)?;
            if !rule.config.agents.iter().all(|a| allowed.contains(a))
                || !ctx.sources.values().any(|s| {
                    !s.temporary && s.project_id == project && rule.config.agents.contains(&s.agent)
                })
                || !valid(&rule.config, &services(state)?)
            {
                waiting = true;
                return Ok(());
            }
            let grant = Grant::issue(&ctx, &rule, owner, true)?;
            let mut grants = runtime.grants.lock().map_err(|_| unavailable())?;
            if grants
                .get(&project)
                .is_some_and(|g| g.owner == owner || g.id != id)
            {
                return Ok(());
            }
            // Keep since, the history cursor and the last dispatch digest.
            // Configuring again here could repeat a billed request.
            grants.insert(project.clone(), grant);
            runtime.restored.notify_waiters();
            runtime.enqueue(&project, &id)?;
            runtime.refresh();
            Ok(())
        })?;
    }
    Ok(waiting)
}

pub(super) async fn run(state: &AppState) {
    let recovery = &state.readonly.memory_automation.renewal;
    let mut delay = 1;
    let mut startup = tokio::time::Instant::now();
    loop {
        let owner = recovery.owner.lock().ok().and_then(|d| *d);
        let mut retry = false;
        if let Some(permit) = state.readonly.intake.acquire_for(Some(PLUGIN))
            && crate::plugin_host::features::active(state, PLUGIN)
        {
            match crate::iam::memory_reader(state, owner).await {
                Ok(reader) => {
                    let snapshot = state.clone();
                    retry = !matches!(
                        blocking::run_with(state.query_capacity.clone(), move || {
                            let _admission = (permit, reader);
                            restore(&snapshot, owner)
                        })
                        .await,
                        Ok(Ok(false))
                    );
                }
                Err((status, _)) => retry = status == StatusCode::SERVICE_UNAVAILABLE,
            }
        }
        tokio::select! {
            _ = recovery.login.notified() => {
                startup = tokio::time::Instant::now();
                delay = 1;
            }
            _ = tokio::time::sleep(Duration::from_secs(delay)), if retry => {
                // A second source scan may finish just after a retry. Keep
                // startup responsive, then back off for unavailable sources.
                let cap = if startup.elapsed() < Duration::from_secs(60) { 2 } else { 60 };
                delay = (delay * 2).min(cap);
            }
        }
    }
}
