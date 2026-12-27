//! Each run requires a fresh live capability. Only separate, explicit project consent can renew it.
use super::*;
use local_agent_core::{
    Provider,
    model_services::{ModelService, ServiceModel},
    sessions::task_memory::Candidate,
};
use rusqlite::{OptionalExtension, params};
use std::{sync::Mutex, time::Duration};
use tokio::sync::Notify;

mod continuity;
mod generation;
mod routing;
mod scheduler;
pub(crate) use routing::Organization;
const INTERVAL: u64 = 120;
const AGENTS: [&str; 4] = ["claude", "opencode", "codex", "hermes"];

#[derive(Default)]
pub(crate) struct Automation {
    renewal: continuity::Restorer,
    pub(super) restored: Notify,
    pub(super) recovery: commands::recovery::Queue,
    pub(super) library: hybrid::Index,
    grants: Mutex<HashMap<String, Grant>>,
    refresh: Notify,
    wake: Notify,
    queued: Mutex<HashMap<String, scheduler::Check>>,
    pub(super) check_admission: std::sync::Arc<tokio::sync::Mutex<()>>,
}
#[derive(Clone)]
pub(super) struct Grant {
    pub vectors: std::sync::Arc<hybrid::Index>,
    pub resident: std::sync::Arc<resident::Cache>,
    pub id: String,
    pub scope: String,
    pub owner: Option<[u8; 32]>,
    service_epoch: u64,
    persistent: bool,
    config: Config,
}

impl Grant {
    fn issue(
        ctx: &Context<'_>,
        rule: &Rule,
        owner: Option<[u8; 32]>,
        persistent: bool,
    ) -> Result<Self> {
        Ok(Self {
            vectors: Default::default(),
            resident: Default::default(),
            id: rule.id.clone(),
            owner,
            scope: ctx.scope.clone(),
            config: rule.config.clone(),
            service_epoch: service_epoch(ctx.state).ok_or_else(changed)?,
            persistent,
        })
    }
}
fn service_epoch(state: &AppState) -> Option<u64> {
    state
        .readonly
        .host
        .acquire(&CapabilityKey {
            name: "business.feature",
            version: 1,
            instance: "builtin.model-services",
        })
        .ok()
        .map(|lease| lease.epoch)
}
impl Automation {
    pub(super) fn refresh(&self) {
        self.refresh.notify_one();
    }
    pub(super) fn grant(&self, project: &str) -> Option<Grant> {
        self.grants.lock().ok()?.get(project).cloned()
    }
    // A fast negative filter only. Publication still needs current() and a live owner.
    pub(super) fn accepts(&self, agent: &str, version: &str) -> bool {
        self.grants.lock().is_ok_and(|grants| {
            grants.values().any(|g| {
                g.config.recipients.iter().any(|r| r == version)
                    && g.config.agents.iter().any(|a| a == agent)
            })
        })
    }
    pub(crate) fn empty(&self) -> bool {
        self.grants.lock().map_or(true, |g| g.is_empty())
    }
}
#[derive(Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Config {
    pub project_id: String,
    pub agents: Vec<String>,
    pub organizer: String,
    pub recipients: Vec<String>,
    // Existing explicit grants used the historical, unreviewed mode.
    #[serde(default)]
    pub confirmed_only: bool,
    // Only a fresh, explicit grant may auto-apply newly observed decisions.
    #[serde(default)]
    pub auto_decisions: bool,
    // Changing a decision from a chat requires a new, explicit project grant.
    #[serde(default)]
    pub chat_commands: bool,
    #[serde(default)]
    pub future_only: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub review_history: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub backfill: bool,
    // Sending repository excerpts requires a separate, explicit opt-in.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub verify_project: bool,
    // A one-time inspection never authorizes later transmissions.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub maintain_project: bool,
    // Verification alone never granted use by the recipient service.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub derive_project: bool,
    // Earlier grants cover only deterministic calculations, never model summaries.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub use_project_facts: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub resume_tasks: bool,
    // Never infer permission to send stored title fragments from an old grant.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub expand_titles: bool,
}
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Receipt {
    // Binds the question and exact outgoing note without retaining either text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub calculation: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unrelated: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<super::confidence::Reason>,
    // Older receipts predate continuation filtering and included follow-ups.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub skip_progress: bool,
    #[serde(default, skip_serializing_if = "activity::Feedback::neutral")]
    pub feedback: activity::Feedback,
    pub session: String,
    pub identity: String,
    pub task: String,
    pub revision: u32,
    pub at: String,
    pub version: String,
}
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Rule {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) history: Option<history::Progress>,
    #[serde(default)]
    pub receipts: Vec<Receipt>,
    #[serde(default)]
    pub last_command: Option<commands::Receipt>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub prior_commands: Vec<commands::Receipt>,
    #[serde(default)]
    pub since: Option<i64>,
    #[serde(default)]
    last_success: Option<String>,
    #[serde(default)]
    last_scope: Option<Coverage>,
    pub id: String,
    pub config: Config,
    status: String,
    #[serde(default)]
    pub(super) change: u64,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    digest: Option<String>,
    last_run: Option<String>,
    pub injections: u64,
    pub last_injection: Option<String>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Coverage {
    sessions: usize,
    available: usize,
    excerpts: usize,
    partial: bool,
    rejected: usize,
}

impl Rule {
    pub(super) fn may_resume(&self, task: &Task) -> bool {
        self.config.resume_tasks
            && task.topic.is_none()
            && task.automatic
            && task.review.is_none()
            && task.progress_only()
            && !task.task_only()
            && !task.conditional()
            && task.entries.iter().filter(|e| e.author == "用户").all(|e| {
                e.kind == Kind::FollowUp
                    && intent::progress(&e.text)
                    && !intent::plan_instruction(&e.text)
                    && self
                        .since
                        .zip(
                            e.at.as_deref()
                                .and_then(|a| chrono::DateTime::parse_from_rfc3339(a).ok()),
                        )
                        .is_some_and(|(since, time)| time.timestamp_millis() > since)
            })
    }
}

pub(super) fn load(state: &AppState, project: &str) -> Result<Option<Rule>> {
    let raw: Option<String> = store::open(state)?
        .query_row(
            "SELECT document FROM task_memory_rules WHERE project=?",
            [project],
            |r| r.get(0),
        )
        .optional()
        .map_err(|_| unavailable())?;
    raw.map(|s| serde_json::from_str(&s).map_err(|_| unavailable()))
        .transpose()
}
pub(super) fn write(state: &AppState, rule: &Rule) -> Result<()> {
    let document = serde_json::to_string(rule).map_err(|_| unavailable())?;
    store::open(state)?
        .execute(
            "INSERT INTO task_memory_rules(project, document) VALUES(?, ?)
             ON CONFLICT(project) DO UPDATE SET document=excluded.document",
            params![rule.config.project_id, document],
        )
        .map_err(|_| unavailable())?;
    Ok(())
}
// A grant covers one immutable publication and all its eligible destinations.
// Do not silently discard a possibly routable host from the consent list.
fn candidates(service: &ModelService) -> impl Iterator<Item = &ServiceModel> {
    service.models.iter().filter(|m| {
        service
            .routing_policy
            .candidate_exclusion(&m.id, &service.default_model_id)
            .is_none()
    })
}

fn supported(service: &ModelService) -> bool {
    service.routing_policy.account_pools.is_empty()
        && candidates(service).next().is_some()
        && candidates(service).all(|m| {
            let p = &m.provider;
            m.child.is_none()
                && p.configured
                && p.enabled_model_ids().contains(&p.model)
                && matches!(
                    p.protocol.as_str(),
                    "messages" | "chat-completions" | "responses"
                )
                && !local_agent_core::providers::subscription::minimax_plan(p)
        })
}

pub(super) fn services(state: &AppState) -> Result<Vec<ModelService>> {
    if !crate::plugin_host::features::active(state, "builtin.model-services") {
        return Ok(vec![]);
    }
    let configs = state
        .providers
        .lock()
        .map_err(|_| unavailable())?
        .inspect_configs();
    let store = state.store.lock().map_err(|_| unavailable())?;
    let mut available = store.model_services().map_err(|_| unavailable())?;
    available.retain(supported);
    if available.iter().any(|s| s.routing_policy.enabled) {
        let attached = routing::attached(state, &store, &configs)?;
        available.retain(|s| !s.routing_policy.enabled || attached.contains_key(&s.id));
    }
    Ok(available)
}

pub(super) fn destination(
    available: &[ModelService],
    version: &str,
    model: &str,
    fingerprint: &str,
) -> bool {
    available
        .iter()
        .find(|s| s.version_id == version)
        .is_some_and(|s| {
            candidates(s).any(|m| {
                m.id == model
                    && local_agent_core::providers::fingerprint(&m.provider) == fingerprint
            })
        })
}

fn valid(config: &Config, services: &[ModelService]) -> bool {
    std::iter::once(&config.organizer)
        .chain(&config.recipients)
        .all(|id| services.iter().any(|s| &s.version_id == id))
}

pub(super) fn current(ctx: &Context<'_>, project: &str, grant: &Grant) -> Result<Rule> {
    current_with_services(ctx, project, grant).map(|(rule, _)| rule)
}

pub(super) fn current_with_services(
    ctx: &Context<'_>,
    project: &str,
    grant: &Grant,
) -> Result<(Rule, Vec<ModelService>)> {
    if ctx.scope != grant.scope
        || service_epoch(ctx.state) != Some(grant.service_epoch)
        || ctx
            .state
            .readonly
            .memory_automation
            .grant(project)
            .is_none_or(|g| g.id != grant.id || g.owner != grant.owner || g.scope != grant.scope)
        || grant.persistent && !continuity::recorded(ctx.state, project, &grant.id)?
    {
        return Err(changed());
    }
    let rule = load(ctx.state, project)?
        .filter(|r| r.id == grant.id && r.config.project_id == project && r.config == grant.config)
        .ok_or_else(changed)?;
    let available = services(ctx.state)?;
    if !valid(&rule.config, &available) {
        return Err(changed());
    }
    Ok((rule, available))
}

impl Rule {
    pub(super) fn edited(&mut self) {
        self.change += 1;
        if self.status == "正在整理" {
            self.status = "任务已修改，已取消旧结果".into();
        }
    }
}

pub(super) fn manual_change(state: &AppState, project: &str) -> Result<()> {
    if let Some(mut rule) = load(state, project)? {
        rule.edited();
        write(state, &rule)?;
        state.readonly.memory_automation.refresh();
    }
    Ok(())
}
fn allowed_agents(state: &AppState) -> Result<Vec<String>> {
    Ok(sessions::authorizations(state)?
        .into_iter()
        .filter_map(|(a, on, _)| {
            (on && AGENTS.contains(&a.as_str()) && state.sessions.source_active(&a)).then_some(a)
        })
        .collect())
}
pub(super) fn check(
    ctx: &Context<'_>,
    project: &str,
    expected: &str,
    owner: Option<[u8; 32]>,
) -> ApiResult {
    let runtime = &ctx.state.readonly.memory_automation;
    let grant = runtime
        .grant(project)
        .filter(|g| g.id == expected && g.owner == owner)
        .ok_or_else(changed)?;
    current(ctx, project, &grant)?;
    runtime.enqueue(project, &grant.id)?;
    json_value(json!({"queued":true}))
}
fn connections(state: &AppState) -> Result<HashMap<String, Vec<String>>> {
    let configs = state
        .providers
        .lock()
        .map_err(|_| unavailable())?
        .inspect_configs();
    let store = state.store.lock().map_err(|_| unavailable())?;
    let mut connections: HashMap<String, Vec<String>> = HashMap::new();
    for item in store
        .model_service_attachments()
        .map_err(|_| unavailable())?
    {
        if let Some(binding) = store
            .dynamic_binding(&item.binding_id)
            .map_err(|_| unavailable())?
            && AGENTS.contains(&binding.agent_id.as_str())
            && configs.iter().any(|c| {
                c.agent_id == binding.agent_id
                    && c.path == binding.scope
                    && c.error.is_none()
                    && c.endpoint.as_ref()
                        == Some(&crate::gateway::dynamic::configured_endpoint(
                            state, &binding,
                        ))
            })
        {
            connections
                .entry(item.installed.version_id)
                .or_default()
                .push(binding.agent_id);
        }
    }
    Ok(connections)
}

pub(super) fn options(
    ctx: &Context<'_>,
    owner: Option<[u8; 32]>,
    session_id: Option<&str>,
) -> Result<Value> {
    let available = services(ctx.state)?;
    let agents = allowed_agents(ctx.state)?;
    let connections = if available.is_empty() {
        HashMap::new()
    } else {
        connections(ctx.state)?
    };
    let session = session_id
        .map(|id| activity::session(ctx, owner, id))
        .transpose()?;
    let choices: Vec<_> = available
        .iter()
        .filter_map(|service| {
            let models = candidates(service)
                .map(|m| {
                    let provider = &m.provider;
                    let url = url::Url::parse(&provider.endpoint).ok()?;
                    Some(format!(
                        "{} · {} · {}",
                        provider.name,
                        provider.model,
                        url.host_str()?
                    ))
                })
                .collect::<Option<Vec<_>>>()?;
            let mode = if service.routing_policy.enabled {
                "动态路由"
            } else {
                "固定模型"
            };
            let label = format!("{} · {mode} · {}", service.name, models.join(" / "));
            let connected = agents
                .iter()
                .filter(|a| {
                    connections
                        .get(&service.version_id)
                        .is_some_and(|v| v.contains(a))
                })
                .collect::<Vec<_>>();
            Some(json!({"id": service.version_id, "label": label, "agents":connected}))
        })
        .collect();
    let mut projects = std::collections::BTreeMap::new();
    let mut observed = HashMap::<_, HashSet<_>>::new();
    let mut updated = HashMap::new();
    for source in ctx.sources.values() {
        if AGENTS.contains(&source.agent.as_str()) {
            projects.insert(&source.project_id, &source.project);
            observed
                .entry(&source.project_id)
                .or_default()
                .insert(&source.agent);
            let last = updated
                .entry(&source.project_id)
                .or_insert(&source.updated_at);
            *last = (*last).max(&source.updated_at);
        }
    }
    let db = store::open(ctx.state)?;
    let mut stmt = db
        .prepare(
            "SELECT r.document,c.rule_id,c.stamp FROM task_memory_rules r
                  LEFT JOIN task_memory_continuity c ON c.project=r.project",
        )
        .map_err(|_| unavailable())?;
    let mut rules = Vec::new();
    for raw in stmt
        .query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, Option<String>>(1)?,
                r.get::<_, Option<String>>(2)?,
            ))
        })
        .map_err(|_| unavailable())?
    {
        let (document, saved, stamp) = raw.map_err(|_| unavailable())?;
        let r: Rule = serde_json::from_str(&document).map_err(|_| unavailable())?;
        let persistent = saved.as_ref() == Some(&r.id);
        let visible = projects.contains_key(&r.config.project_id);
        let ready = visible && valid(&r.config, &available);
        let grant = ctx
            .state
            .readonly
            .memory_automation
            .grant(&r.config.project_id);
        let active = ready
            && grant.as_ref().is_some_and(|g| {
                g.scope == ctx.scope
                    && g.id == r.id
                    && g.persistent == persistent
                    && g.config == r.config
                    && g.owner == owner
                    && service_epoch(ctx.state) == Some(g.service_epoch)
            });
        // The project can appear before the startup worker issues its grant.
        // A stale live grant, new owner or changed service still needs consent.
        let restoring = ready
            && persistent
            && grant.as_ref().is_none_or(|g| g.owner != owner)
            && r.config.agents.iter().all(|a| agents.contains(a))
            && stamp.is_some_and(|s| continuity::stamp(ctx.state, &r, owner).is_ok_and(|v| s == v));
        let last_command = r
            .last_command
            .as_ref()
            .filter(|c| active && c.visible(ctx, &r.config));
        rules.push(json!({"lastCommand":last_command.map(|c| c.summary(ctx)), "id":r.id,"projectId":r.config.project_id,"active":active,"config":visible.then_some(&r.config),
            "persistent":visible && persistent,"restoring":restoring,
            "status":if active{&r.status}else if restoring{"正在恢复自动记忆"}else{"授权已暂停，请重新确认"},"since":r.since,"lastRun":r.last_run,
            "lastSuccess":r.last_success,"coverage":r.last_scope,"history":r.history.as_ref().filter(|_|visible).map(history::Progress::stats),
            "injections":r.injections,"lastInjection":r.last_injection}));
    }
    let mut projects = projects.into_iter().collect::<Vec<_>>();
    projects.sort_by(|(a, _), (b, _)| updated[b].cmp(updated[a]));
    let projects: Vec<_> = projects
        .into_iter()
        .map(|(id, name)| {
            let seen = agents
                .iter()
                .filter(|a| observed[id].contains(a))
                .collect::<Vec<_>>();
            json!({"id":id,"name":name,"agents":agents,"observed":seen})
        })
        .collect();
    drop(stmt);
    drop(db);
    let pending = ctx.publish(|| commands::pending::sources(ctx))?;
    Ok(
        json!({"services":choices,"projects":projects,"rules":rules,"pendingSources":pending,
        "session":session}),
    )
}
pub(super) fn configure(
    ctx: &Context<'_>,
    owner: Option<[u8; 32]>,
    mut config: Config,
    expected: Option<String>,
    persistent: bool,
    reprocess_history: bool,
) -> ApiResult {
    let project = &config.project_id;
    let previous = load(ctx.state, project)?;
    if previous.as_ref().map(|r| &r.id) != expected.as_ref() {
        return Err(changed());
    }
    config.agents.sort();
    config.agents.dedup();
    config.recipients.sort();
    config.recipients.dedup();
    let allowed = allowed_agents(ctx.state)?;
    if config.expand_titles && (config.future_only || config.recipients.is_empty()) {
        return Err(error(
            "生成历史标题别称需要授权历史整理和跨会话使用。".into(),
        ));
    }
    if config.chat_commands && (!config.auto_decisions || config.recipients.is_empty()) {
        return Err(error(
            "对话管理需要开启明确决定自动记忆和跨会话使用。".into(),
        ));
    }
    if reprocess_history && !config.backfill
        || config.use_project_facts && (!config.derive_project || !config.confirmed_only)
        || config.derive_project && (!config.verify_project || config.recipients.is_empty())
        || config.maintain_project && !config.verify_project
        || config.verify_project && !config.backfill
        || config.backfill && (config.future_only || !config.confirmed_only)
        || config.review_history && (config.future_only || !config.auto_decisions)
        || config.resume_tasks && (config.recipients.is_empty() || !config.confirmed_only)
    {
        return Err(error("历史整理和任务交接的授权范围不匹配。".into()));
    }
    if config.auto_decisions
        && (!(config.future_only || config.review_history) || !config.confirmed_only)
    {
        return Err(error(
            "自动采纳只适用于新内容，不能同时允许未经核对的建议。".into(),
        ));
    }
    if config.agents.is_empty()
        || config.agents.iter().any(|a| !allowed.contains(a))
        || !ctx
            .sources
            .values()
            .any(|s| s.project_id == *project && config.agents.contains(&s.agent))
        || config.recipients.len() > 1
        || !valid(&config, &services(ctx.state)?)
    {
        return Err(error("来源或模型服务不可用，请核对项目和服务版本。".into()));
    }
    let runtime = &ctx.state.readonly.memory_automation;
    let mut grants = runtime.grants.lock().map_err(|_| unavailable())?;
    let rule = Rule {
        history: config.backfill.then(|| {
            history::Progress::start(
                ctx,
                &config,
                previous
                    .as_ref()
                    .filter(|_| !reprocess_history)
                    .and_then(|r| r.history.as_ref()),
            )
        }),
        last_command: None,
        prior_commands: vec![],
        last_success: previous.as_ref().and_then(|p| p.last_success.clone()),
        receipts: previous.map(|p| p.receipts).unwrap_or_default(),
        last_scope: None,
        since: (config.backfill
            || config.future_only
            || config.review_history
            || config.resume_tasks)
            .then(|| chrono::Utc::now().timestamp_millis()),
        id: Uuid::new_v4().to_string(),
        config,
        status: "等待本机检查".into(),
        change: 0,
        digest: None,
        last_run: None,
        injections: 0,
        last_injection: None,
    };
    let grant = Grant::issue(ctx, &rule, owner, persistent)?;
    {
        let db = store::open(ctx.state)?;
        let tx = db.unchecked_transaction().map_err(|_| unavailable())?;
        commands::pending::retain(&tx, &rule.config, true)?;
        continuity::replace(ctx, &tx, &rule, owner, persistent)?;
        write(ctx.state, &rule)?;
        tx.commit().map_err(|_| unavailable())?;
    }
    grants.insert(rule.config.project_id.clone(), grant);
    runtime.refresh();
    runtime.enqueue(&rule.config.project_id, &rule.id)?;
    json_value(json!({"enabled":true}))
}
pub(super) fn pause(ctx: &Context<'_>, project: &str, expected: &str) -> ApiResult {
    let mut rule = load(ctx.state, project)?
        .filter(|r| r.id == expected)
        .ok_or_else(changed)?;
    ctx.state
        .readonly
        .memory_automation
        .grants
        .lock()
        .map_err(|_| unavailable())?
        .remove(project);
    rule.id = Uuid::new_v4().to_string();
    rule.status = "已暂停".into();
    let db = store::open(ctx.state)?;
    let tx = db.unchecked_transaction().map_err(|_| unavailable())?;
    commands::pending::retain(&tx, &rule.config, false)?;
    continuity::remove(&tx, project)?;
    write(ctx.state, &rule)?;
    tx.commit().map_err(|_| unavailable())?;
    json_value(json!({"paused":true}))
}

pub(crate) async fn run(state: AppState, lifecycle: crate::runtime::Runtime) {
    tokio::select! {
        _=lifecycle.stopped()=>{},
        _=continuity::run(&state)=>{},
        _=state.readonly.memory_automation.recovery.run(&state)=>{},
        _=refresh_indexes(&state)=>{},
        _=scheduler::run(&state)=>{},
    }
}

// Coalesce edits independently of the organizer. Updating an index never
// waits for an upstream generation or makes an additional model request.
async fn refresh_indexes(state: &AppState) {
    let runtime = &state.readonly.memory_automation;
    loop {
        runtime.refresh.notified().await;
        let Ok(grants) = runtime.grants.lock().map(|g| g.clone()) else {
            return;
        };
        for (project, grant) in grants {
            if grant.config.recipients.is_empty() {
                continue;
            }
            let Some(_permit) = state.readonly.intake.acquire_for(Some(PLUGIN)) else {
                continue;
            };
            let Ok(_reader) = crate::iam::memory_reader(state, grant.owner).await else {
                continue;
            };
            let service = state.clone();
            let _ = blocking::run_with(state.query_capacity.clone(), move || {
                resident::warm(&service, &project, &grant)
            })
            .await;
        }
    }
}
