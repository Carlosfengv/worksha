//! A text-only, single-writer surface for the native session reader. The
//! desktop selects the directory. A source row alone is never an execution grant.
use super::{
    Agent, Error, Kind, MAX_MESSAGE, Operation, Scope, Workbench, claude, conflict, failure,
    identifier, live, recipient, store_error, workbench,
};
use crate::{AppState, api};
use axum::{
    Json,
    extract::State,
    http::{HeaderMap, StatusCode},
};
use local_agent_core::sessions::sanitize_label;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::sync::watch;
use uuid::Uuid;

const TTL: Duration = Duration::from_secs(900);
const STALE: &str = "对话授权或原会话已变化，请重新打开并核对。";
const UNKNOWN: &str = "未能确认本轮结果。请在原生会话中核对，避免重复发送。";

#[derive(Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub(super) enum Action {
    Models {
        agent: Agent,
    },
    Prepare {
        agent: Agent,
        session_id: Option<String>,
        directory: Option<PathBuf>,
        choice: Option<String>,
        #[serde(default)]
        handoff: bool,
    },
    Send {
        permit: Uuid,
        operation_id: String,
        revision: u64,
        text: String,
    },
    Read {
        permit: Uuid,
        operation_id: String,
    },
    Stop {
        permit: Uuid,
        operation_id: String,
    },
    Close {
        permit: Uuid,
    },
}

#[derive(Clone)]
pub(super) struct Target {
    pub(super) directory: PathBuf,
    pub(super) native: String,
    pub(super) existing: bool,
    pub(super) choice: Option<String>,
    handoff_revision: Option<u64>,
    agent: Agent,
    directory_identity: (u64, u64),
    scope: Scope,
    source: u64,
    project: Option<String>,
}

#[derive(PartialEq, Clone)]
pub(super) struct Route {
    pub(super) model: String,
    pub(super) endpoint: String,
    pub(super) pin: Option<recipient::Pin>,
    pub(super) version: String,
    pub(super) identity: String,
    pub(super) history: String,
}

fn directory_identity(directory: &Path, bench: &Workbench) -> Result<(u64, u64), Error> {
    let error =
        || conflict("请选择本人拥有的具体项目目录，不能使用个人主目录、共享可写目录或已替换的路径");
    let meta = directory.symlink_metadata().map_err(|_| error())?;
    // SAFETY: geteuid is a read-only process query.
    let uid = unsafe { libc::geteuid() };
    if !meta.is_dir()
        || directory.parent().is_none()
        || directory == bench.source_home
        || dirs::home_dir().as_deref() == Some(directory)
        || directory.canonicalize().ok().as_deref() != Some(directory)
        || directory
            .to_str()
            .is_none_or(|s| s.chars().any(char::is_control))
        || meta.mode() & 0o022 != 0
        || meta.uid() != uid
    {
        return Err(error());
    }
    Ok((meta.dev(), meta.ino()))
}

fn authorization(state: &AppState, agent: Agent) -> Result<u64, Error> {
    let id = agent.binary();
    if state.sessions.source_active(id)
        && crate::plugin_host::features::active(state, crate::plugin_host::features::WORKBENCH)
        && let Some((_, true, revision)) = crate::sessions::authorizations(state)?
            .into_iter()
            .find(|s| s.0 == id)
    {
        return Ok(revision);
    }
    Err(conflict(
        "请先启用 Agent 对话插件，并在 Agents 中授权读取对应原生会话",
    ))
}

impl Target {
    pub(super) fn check(&self, state: &AppState, bench: &Workbench) -> Result<(), Error> {
        Scope::check(bench, state, Some(&self.scope))?;
        if let Some(revision) = self.handoff_revision
            && authorization(state, Agent::Claude)? != revision
        {
            return Err(conflict(STALE));
        }
        if authorization(state, self.agent)? != self.source
            || directory_identity(&self.directory, bench)? != self.directory_identity
            || (self.project.is_some()
                && crate::projects::hidden(state)?
                    .iter()
                    .any(|p| Some(&p.id) == self.project.as_ref()))
        {
            return Err(conflict(STALE));
        }
        Ok(())
    }
}

struct Thread {
    permit: Uuid,
    expires: Instant,
    target: Target,
    route: Route,
    revision: u64,
    operation: String,
    phase: &'static str,
    stop: Option<watch::Sender<bool>>,
    answer: String,
    error: Option<String>,
}

impl Thread {
    fn snapshot(&self) -> Value {
        json!({"permit":self.permit,"agent":self.target.agent,"project":self.target.directory,
            "sessionId":format!("{}:{}",self.target.agent.binary(),self.target.native),
            "model":self.route.pin.as_ref().map_or(self.route.model.as_str(), |p| &p.model),"gateway":self.route.pin.is_some(),"destination":self.route.endpoint,"version":self.route.version,
            "revision":self.revision,"operationId":self.operation,"phase":self.phase,
            "answer":sanitize_label(&self.answer,MAX_MESSAGE),"error":self.error})
    }
}

#[derive(Default)]
pub(super) struct Conversations(Mutex<Option<Thread>>);
impl Conversations {
    pub(super) fn busy(&self) -> bool {
        self.0
            .lock()
            .map_or(true, |slot| slot.as_ref().is_some_and(|t| t.stop.is_some()))
    }
    pub(super) fn cancel(&self) {
        if let Ok(mut slot) = self.0.lock() {
            if let Some(stop) = slot.as_ref().and_then(|t| t.stop.as_ref()) {
                stop.send_replace(true);
            } else {
                *slot = None;
            }
        }
    }
    fn get(&self) -> Result<std::sync::MutexGuard<'_, Option<Thread>>, Error> {
        self.0.lock().map_err(store_error)
    }
}

// Capture the original turn before any asynchronous routing, credential
// lookup or retry. A closed watch means the turn has already ended.
#[derive(Clone)]
pub(crate) struct Delivery {
    pin: recipient::Pin,
    claude: bool,
    stop: watch::Receiver<bool>,
}

impl Delivery {
    pub(crate) fn allows(
        &self,
        route: Option<&local_agent_core::observation::RouteEvidence>,
        provider: &local_agent_core::Provider,
        key: Option<&[u8]>,
    ) -> bool {
        self.stop.has_changed().is_ok()
            && !*self.stop.borrow()
            && self.pin.matches(route, provider)
            && (!self.claude || key.is_some_and(|k| k.starts_with(b"sk-ant-api")))
    }
}

pub(crate) fn delivery(
    state: &AppState,
    agent: &str,
    session: Option<&str>,
    requested: Option<&str>,
) -> Result<Option<Delivery>, &'static str> {
    let Some(bench) = state.workbench.as_ref().and_then(|r| r.current()) else {
        return Ok(None);
    };
    let slot = bench.conversations.get().map_err(|_| STALE)?;
    let Some(thread) = slot.as_ref().filter(|t| t.target.agent.binary() == agent) else {
        return Ok(None);
    };
    let (Some(stop), Some(pin)) = (&thread.stop, &thread.route.pin) else {
        return Ok(None);
    };
    if session.is_none() && requested == Some(pin.alias.as_str()) {
        return Err("无法核对当前网关对话的会话编号");
    }
    if session != Some(format!("{agent}:{}", thread.target.native).as_str()) {
        return Ok(None);
    }
    if thread.phase != "running" || *stop.borrow() || requested != Some(pin.alias.as_str()) {
        return Err("对话已停止或网关模型与授权不符，未发送请求");
    }
    Ok(Some(Delivery {
        pin: pin.clone(),
        claude: thread.target.agent == Agent::Claude,
        stop: stop.subscribe(),
    }))
}

async fn inspect(state: &AppState, bench: &Workbench, target: &Target) -> Result<Route, Error> {
    target.check(state, bench)?;
    let route = match target.agent {
        Agent::Claude => claude::dialogue::inspect(state, bench, target).await?,
        Agent::Opencode => live::dialogue::inspect(state, bench, target).await?,
    };
    target.check(state, bench)?;
    Ok(route)
}

async fn prepare(
    state: &AppState,
    bench: &Arc<Workbench>,
    agent: Agent,
    session: Option<String>,
    directory: Option<PathBuf>,
    choice: Option<String>,
    handoff: bool,
) -> api::ApiResult {
    if choice
        .as_ref()
        .is_some_and(|c| c.len() != 64 || !c.bytes().all(|b| b.is_ascii_hexdigit()))
        || handoff && (agent != Agent::Opencode || session.is_none() || choice.is_none())
        || (session.is_some() && !handoff && agent == Agent::Opencode && choice.is_some())
    {
        return Err(conflict("所选会话或模型不可用，请重新选择"));
    }
    let scope = Scope::current(bench, state)?;
    let source = authorization(state, agent)?;
    let origin = if handoff { Agent::Claude } else { agent };
    let handoff_revision = handoff.then(|| authorization(state, origin)).transpose()?;
    let existing = session.is_some() && !handoff;
    let (native, directory, project) = match (session, directory) {
        (Some(id), None) => {
            let sessions = state.sessions.clone();
            let mut summary = crate::blocking::run_with(state.query_capacity.clone(), move || {
                sessions
                    .conversation(&id, None, None)
                    .map(|p| p.session)
                    .map_err(crate::native_error)
            })
            .await
            .map_err(|_| conflict("会话读取繁忙"))??;
            local_agent_core::projects::visibility::mark_session(
                &mut summary,
                &crate::projects::hidden(state)?,
            );
            if summary.agent_id != origin.binary()
                || summary.project_hidden
                || summary.partial
                || summary.external_source_id.is_some()
                || summary.status != "imported"
                || summary.id != format!("{}:{}", origin.binary(), summary.native_id)
                || (origin == Agent::Claude
                    && summary
                        .agent_products
                        .iter()
                        .any(|id| id == "claude-code-desktop"))
            {
                return Err(conflict(
                    "仅能继续完整、可核对的本机 CLI 或 OpenCode 共享会话",
                ));
            }
            (
                if handoff {
                    format!("ses_{}", Uuid::new_v4().simple())
                } else {
                    summary.native_id
                },
                PathBuf::from(
                    summary
                        .project_path
                        .ok_or_else(|| conflict("原项目路径未知"))?,
                ),
                summary.project_id,
            )
        }
        (None, Some(path)) => {
            let id = Uuid::new_v4();
            (
                match agent {
                    Agent::Claude => id.to_string(),
                    Agent::Opencode => format!("ses_{}", id.simple()),
                },
                path,
                None,
            )
        }
        _ => return Err(conflict("请通过原生目录选择器创建，或选择已有本机会话")),
    };
    let target = Target {
        choice,
        handoff_revision,
        directory_identity: directory_identity(&directory, bench)?,
        directory,
        native,
        existing,
        agent,
        scope,
        source,
        project,
    };
    let route = inspect(state, bench, &target).await?;
    let mut slot = bench.conversations.get()?;
    if slot.as_ref().is_some_and(|t| t.stop.is_some()) {
        return Err(conflict("已有一轮对话正在执行，请等待完成"));
    }
    let thread = Thread {
        permit: Uuid::new_v4(),
        expires: Instant::now() + TTL,
        route,
        target,
        revision: 0,
        phase: "ready",
        operation: String::new(),
        answer: String::new(),
        error: None,
        stop: None,
    };
    let result = thread.snapshot();
    *slot = Some(thread);
    api::json_value(result)
}

pub(super) async fn act(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(input): Json<Action>,
) -> api::ApiResult {
    let expected = std::env::var("WORKSHA_DESKTOP_RUN")
        .ok()
        .and_then(|s| Uuid::parse_str(&s).ok());
    let run = headers
        .get("x-worksha-run")
        .and_then(|s| s.to_str().ok())
        .and_then(|s| Uuid::parse_str(s).ok());
    if expected.is_none() || run != expected || state.workbench.is_none() {
        return Err(failure(
            StatusCode::FORBIDDEN,
            "desktop_required",
            "仅支持本次桌面应用启动的本地服务",
        ));
    }
    let bench = workbench(&state)?.clone();
    let permit = match input {
        Action::Models { agent } => {
            let revision = authorization(&state, agent)?;
            let choices = recipient::choices(&state, &bench, agent).await?;
            if authorization(&state, agent)? != revision {
                return Err(conflict(STALE));
            }
            return api::json_value(choices);
        }
        Action::Prepare {
            agent,
            session_id,
            directory,
            choice,
            handoff,
        } => {
            return prepare(
                &state, &bench, agent, session_id, directory, choice, handoff,
            )
            .await;
        }
        Action::Read { permit, .. }
        | Action::Stop { permit, .. }
        | Action::Close { permit }
        | Action::Send { permit, .. } => permit,
    };
    let target = {
        let slot = bench.conversations.get()?;
        slot.as_ref()
            .filter(|t| t.permit == permit)
            .ok_or_else(|| conflict(STALE))?
            .target
            .clone()
    };
    target.check(&state, &bench)?;
    let storage = bench.lock()?;
    let mut slot = bench.conversations.get()?;
    let thread = slot
        .as_mut()
        .filter(|t| {
            t.permit == permit
                && t.phase != "closing"
                && (t.stop.is_some() || t.expires > Instant::now())
        })
        .ok_or_else(|| conflict(STALE))?;
    match input {
        Action::Read { operation_id, .. } | Action::Stop { operation_id, .. }
            if thread.operation != operation_id =>
        {
            Err(conflict("轮次已更换，请核对原会话"))
        }
        Action::Read { .. } => api::json_value(thread.snapshot()),
        Action::Stop { .. } => {
            if let Some(stop) = &thread.stop {
                stop.send_replace(true);
                thread.phase = "stopping";
            }
            api::json_value(thread.snapshot())
        }
        Action::Close { .. } => {
            if let Some(stop) = &thread.stop {
                stop.send_replace(true);
                thread.expires = Instant::now();
                thread.phase = "closing";
                thread.answer.clear();
            } else {
                *slot = None;
            }
            api::json_value(Value::Null)
        }
        Action::Send {
            operation_id,
            revision,
            text,
            ..
        } => {
            identifier(&operation_id)?;
            let text = text.trim();
            if text.is_empty()
                || text.len() > MAX_MESSAGE
                || text.starts_with('/')
                || text.contains('\0')
            {
                return Err(conflict("仅支持不超过 24 KB 的文本消息，不支持斜杠命令"));
            }
            let op = Operation::new(
                Kind::Conversation,
                &operation_id,
                &target.native,
                json!([permit, revision, thread.route.identity, text]),
            );
            if op.prior(&storage.db)?.is_some() {
                return if thread.operation == operation_id {
                    api::json_value(thread.snapshot())
                } else {
                    Err(conflict("已记录该操作，请核对历史"))
                };
            }
            if storage.closing
                || storage.active.is_some()
                || thread.stop.is_some()
                || thread.revision != revision
                || !matches!(thread.phase, "ready" | "completed")
            {
                return Err(conflict("会话已更新或上一轮结果待核查，请勿重复发送"));
            }
            op.save(&storage.db, false, Some(revision), Some(&target.native))?;
            let (stop, receiver) = watch::channel(false);
            thread.stop = Some(stop);
            thread.phase = "running";
            thread.operation = operation_id.clone();
            thread.answer.clear();
            let turn = Turn {
                state: state.clone(),
                bench: bench.clone(),
                target,
                route: thread.route.clone(),
                operation: operation_id,
                permit,
                revision,
                stop: receiver,
                text: text.to_owned(),
            };
            tokio::spawn(turn.run());
            api::json_value(thread.snapshot())
        }
        Action::Prepare { .. } | Action::Models { .. } => unreachable!(),
    }
}

pub(super) struct Turn {
    pub(super) state: AppState,
    pub(super) bench: Arc<Workbench>,
    pub(super) target: Target,
    pub(super) route: Route,
    pub(super) operation: String,
    pub(super) text: String,
    pub(super) stop: watch::Receiver<bool>,
    revision: u64,
    permit: Uuid,
}

impl Turn {
    pub(super) fn validate(&self) -> Result<(), Error> {
        if *self.stop.borrow() {
            return Err(stopped());
        }
        self.target.check(&self.state, &self.bench)
    }
    pub(super) fn update(&self, text: &str) -> Result<(), Error> {
        self.validate()?;
        let mut slot = self.bench.conversations.get()?;
        let thread = slot
            .as_mut()
            .filter(|t| t.permit == self.permit && t.operation == self.operation)
            .ok_or_else(|| conflict(STALE))?;
        thread.answer = text[..text.floor_char_boundary(2 * MAX_MESSAGE)].into();
        Ok(())
    }
    async fn execute(&self) -> Result<String, Error> {
        self.validate()?;
        match self.target.agent {
            Agent::Claude => claude::dialogue::send(self).await,
            Agent::Opencode => live::dialogue::send(self).await,
        }
    }
    async fn run(self) {
        let result = tokio::time::timeout(Duration::from_secs(300), self.execute())
            .await
            .unwrap_or_else(|_| Err(super::operations::unknown()));
        let allowed = self.target.check(&self.state, &self.bench).is_ok();
        if let Ok(storage) = self.bench.lock()
            && let Ok(mut slot) = self.bench.conversations.get()
            && let Some(t) = slot
                .as_mut()
                .filter(|t| t.permit == self.permit && t.operation == self.operation)
        {
            t.stop = None;
            t.expires = Instant::now() + TTL;
            t.revision += 1;
            if !allowed || t.phase == "closing" {
                *slot = None;
            } else {
                let receipt = Operation::new(
                    Kind::Conversation,
                    &self.operation,
                    &self.target.native,
                    json!([self.permit, self.revision, self.route.identity, self.text]),
                );
                match result {
                    Ok(history)
                        if receipt
                            .save(
                                &storage.db,
                                true,
                                Some(t.revision),
                                Some(&self.target.native),
                            )
                            .is_ok() =>
                    {
                        t.phase = "completed";
                        t.target.existing = true;
                        t.route.history = history;
                    }
                    result => {
                        let (phase, message) = match &result {
                            Err((_, body)) => match body.0["code"].as_str() {
                                Some("conversation_stopped") => ("stopped", "已停止本轮对话"),
                                Some("workbench_conflict" | "model_route_unavailable") => {
                                    ("failed", body.0["message"].as_str().unwrap_or(UNKNOWN))
                                }
                                _ => ("unknown", UNKNOWN),
                            },
                            Ok(_) => ("unknown", UNKNOWN),
                        };
                        t.phase = phase;
                        t.error = Some(message.into());
                    }
                }
            }
        }
        self.bench.drained.notify_one();
        if allowed {
            let _ = crate::sessions::work::refresh(&self.state);
        }
    }
}

pub(super) fn stopped() -> Error {
    failure(
        StatusCode::CONFLICT,
        "conversation_stopped",
        "本轮对话已停止",
    )
}
