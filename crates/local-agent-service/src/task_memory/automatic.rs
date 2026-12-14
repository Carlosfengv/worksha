//! Project-level consent is a live capability. Only preferences and run receipts persist.
use super::*;
use local_agent_core::{
    Provider,
    model_services::{ModelService, ServiceModel},
    sessions::task_memory::Candidate,
};
use rusqlite::{OptionalExtension, params};
use std::sync::Mutex;
use tokio::sync::Notify;

mod generation;
mod routing;
pub(crate) use routing::Organization;
const INTERVAL: u64 = 120;
const AGENTS: [&str; 4] = ["claude", "opencode", "codex", "hermes"];

#[derive(Default)]
pub(crate) struct Automation {
    pub(super) library: hybrid::Index,
    grants: Mutex<HashMap<String, Grant>>,
    wake: Notify,
    queued: Mutex<HashSet<String>>,
}
#[derive(Clone)]
pub(super) struct Grant {
    pub vectors: std::sync::Arc<hybrid::Index>,
    pub id: String,
    pub scope: String,
    pub owner: Option<[u8; 32]>,
    service_epoch: u64,
    config: Config,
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
    fn enqueue(&self, project: &str) -> Result<()> {
        self.queued
            .lock()
            .map_err(|_| unavailable())?
            .insert(project.to_owned());
        self.wake.notify_one();
        Ok(())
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
}
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Rule {
    pub id: String,
    pub config: Config,
    status: String,
    #[serde(default)]
    change: u64,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    digest: Option<String>,
    last_run: Option<String>,
    pub injections: u64,
    pub last_injection: Option<String>,
}

fn load(state: &AppState, project: &str) -> Result<Option<Rule>> {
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
    let store = state.store.lock().map_err(|_| unavailable())?;
    let mut available = store.model_services().map_err(|_| unavailable())?;
    available.retain(supported);
    if available.iter().any(|s| s.routing_policy.enabled) {
        let attached = routing::attached(&store)?;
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
    if ctx.scope != grant.scope
        || service_epoch(ctx.state) != Some(grant.service_epoch)
        || ctx
            .state
            .readonly
            .memory_automation
            .grant(project)
            .is_none_or(|g| g.id != grant.id)
    {
        return Err(changed());
    }
    let rule = load(ctx.state, project)?
        .filter(|r| r.id == grant.id && r.config.project_id == project)
        .ok_or_else(changed)?;
    if !valid(&rule.config, &services(ctx.state)?) {
        return Err(changed());
    }
    Ok(rule)
}

pub(super) fn manual_change(state: &AppState, project: &str) -> Result<()> {
    if let Some(mut rule) = load(state, project)? {
        rule.change += 1;
        if rule.status == "正在整理" {
            rule.status = "任务已修改，已取消旧结果".into()
        }
        write(state, &rule)?;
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
    runtime.enqueue(project)?;
    json_value(json!({"queued":true}))
}
pub(super) fn options(ctx: &Context<'_>, owner: Option<[u8; 32]>) -> Result<Value> {
    let available = services(ctx.state)?;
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
            Some(json!({"id": service.version_id, "label": label}))
        })
        .collect();
    let mut projects = std::collections::BTreeMap::new();
    for source in ctx.sources.values() {
        if AGENTS.contains(&source.agent.as_str()) {
            projects.insert(&source.project_id, &source.project);
        }
    }
    let db = store::open(ctx.state)?;
    let mut stmt = db
        .prepare("SELECT document FROM task_memory_rules")
        .map_err(|_| unavailable())?;
    let mut rules = Vec::new();
    for raw in stmt
        .query_map([], |r| r.get::<_, String>(0))
        .map_err(|_| unavailable())?
    {
        let r: Rule =
            serde_json::from_str(&raw.map_err(|_| unavailable())?).map_err(|_| unavailable())?;
        let visible = projects.contains_key(&r.config.project_id);
        let active = visible
            && valid(&r.config, &available)
            && ctx
                .state
                .readonly
                .memory_automation
                .grant(&r.config.project_id)
                .is_some_and(|g| {
                    g.scope == ctx.scope
                        && g.id == r.id
                        && g.owner == owner
                        && service_epoch(ctx.state) == Some(g.service_epoch)
                });
        rules.push(json!({"id":r.id,"projectId":r.config.project_id,"active":active,"config":visible.then_some(&r.config),
            "status":if active{&r.status}else{"授权已暂停，请重新确认"},"lastRun":r.last_run,"injections":r.injections,"lastInjection":r.last_injection}));
    }
    let agents = allowed_agents(ctx.state)?;
    let projects: Vec<_> = projects
        .into_iter()
        .map(|(id, name)| json!({"id":id,"name":name,"agents":agents}))
        .collect();
    Ok(json!({"services":choices,"projects":projects,"rules":rules}))
}
pub(super) fn configure(
    ctx: &Context<'_>,
    owner: Option<[u8; 32]>,
    mut config: Config,
    expected: Option<String>,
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
        id: Uuid::new_v4().to_string(),
        config,
        status: "等待本机检查".into(),
        change: 0,
        digest: None,
        last_run: None,
        injections: 0,
        last_injection: None,
    };
    write(ctx.state, &rule)?;
    grants.insert(
        rule.config.project_id.clone(),
        Grant {
            vectors: Default::default(),
            id: rule.id,
            owner,
            scope: ctx.scope.clone(),
            config: rule.config.clone(),
            service_epoch: service_epoch(ctx.state).ok_or_else(changed)?,
        },
    );
    runtime.enqueue(&rule.config.project_id)?;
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
    write(ctx.state, &rule)?;
    json_value(json!({"paused":true}))
}

pub(crate) async fn run(state: AppState, lifecycle: crate::runtime::Runtime) {
    let runtime = &state.readonly.memory_automation;
    let mut timer = tokio::time::interval(std::time::Duration::from_secs(INTERVAL));
    timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        let due = tokio::select! {
            _=lifecycle.stopped()=>return,
            _=runtime.wake.notified()=>runtime.queued.lock().ok().map(|mut ids|std::mem::take(&mut *ids)),
            _=timer.tick()=>None
        };
        let Ok(grants) = runtime.grants.lock().map(|g| g.clone()) else {
            return;
        };
        for (project, grant) in grants {
            if due.as_ref().is_some_and(|ids| !ids.contains(&project)) {
                continue;
            }
            let Some(_permit) = state.readonly.intake.acquire_for(Some(PLUGIN)) else {
                continue;
            };
            tokio::select! {
                _=lifecycle.stopped()=>return,
                _=generation::organize(&state,project,grant)=>{}
            }
        }
    }
}
