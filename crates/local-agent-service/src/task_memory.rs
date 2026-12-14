//! Owner-managed tasks and opt-in model curation. Store evidence-linked excerpts only.
use crate::{ApiResult, AppState, blocking, error, json_value, native_error, projects, sessions};
use axum::{Json, extract::State, http::StatusCode, routing::post};
use local_agent_core::{
    plugin::CapabilityKey,
    sessions::task_memory::{Kind, MAX_SESSIONS, Source, clean},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use uuid::Uuid;

#[cfg(target_os = "macos")]
mod assets;
mod automatic;
mod bge;
mod confidence;
mod e5;
mod hybrid;
mod injection;
mod mcp;
mod multilingual;
mod retrieval;
mod scope;
pub(crate) use automatic::{Automation, Organization, run};
pub(crate) use injection::{Injection, inject};
mod store;
pub(crate) use mcp::{Shares, mcp_routes};
pub(crate) const PLUGIN: &str = "builtin.task-memory";
type Failure = (StatusCode, Json<Value>);
type Result<T> = std::result::Result<T, Failure>;

pub(crate) fn routes() -> crate::routes::Routes {
    crate::routes::Routes::owned(PLUGIN, &["/api/task-memory"])
        .route("/api/task-memory", post(manage))
        .route("/api/task-memory/export", post(mcp::export))
        .body_limit(256 * 1024)
}

#[derive(Deserialize)]
#[serde(
    tag = "action",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
enum Action {
    List {
        query: String,
    },
    Sources {
        query: String,
        project_id: Option<String>,
        session_id: Option<String>,
        #[serde(default)]
        offset: usize,
        limit: Option<usize>,
    },
    Automation,
    Check {
        project_id: String,
        expected: String,
    },
    Configure {
        config: automatic::Config,
        expected: Option<String>,
    },
    Pause {
        project_id: String,
        expected: String,
    },
    Preview {
        session_ids: Vec<String>,
    },
    Save {
        id: String,
        revision: u32,
        title: String,
        session_ids: Vec<String>,
        entries: Vec<Edit>,
    },
    Read {
        id: String,
        revision: u32,
    },
    Forget {
        id: String,
        revision: u32,
    },
    Revoke {
        id: String,
        revision: u32,
    },
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Request {
    scope: Option<String>,
    action: Action,
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Edit {
    key: String,
    kind: Kind,
    text: String,
}

#[derive(Clone, Serialize, Deserialize)]
struct Field {
    key: String,
    text: String,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Entry {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    fields: Vec<Field>,
    key: String,
    kind: Kind,
    text: String,
    session_id: String,
    event_id: String,
    author: String,
    at: Option<String>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Task {
    id: String,
    revision: u32,
    updated_at: String,
    title: String,
    project_id: String,
    origins: HashMap<String, String>,
    entries: Vec<Entry>,
    #[serde(default)]
    automatic: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    concepts: Vec<String>,
    partial: bool,
}

fn changed() -> Failure {
    (
        StatusCode::CONFLICT,
        Json(json!({"message":"任务、项目或来源已变化，请刷新后重新核对。"})),
    )
}
fn unavailable() -> Failure {
    error("任务记忆暂不可用，请刷新核对结果。".into())
}

fn scope(state: &AppState) -> Result<String> {
    let lease = state
        .readonly
        .host
        .acquire(&CapabilityKey {
            name: "business.feature",
            version: 1,
            instance: PLUGIN,
        })
        .map_err(|_| changed())?;
    let store = state.store.lock().map_err(|_| unavailable())?;
    let key = json!([
        store.database_id().map_err(|_| unavailable())?,
        state.readonly.memory_shares.instance,
        state.readonly.memory_shares.visibility_epoch(),
        lease.epoch,
        sessions::authorizations(state)?,
        projects::hidden(state)?
    ]);
    Ok(format!("{:x}", Sha256::digest(key.to_string())))
}

struct Context<'a> {
    state: &'a AppState,
    scope: String,
    sources: HashMap<String, Source>,
}

impl<'a> Context<'a> {
    fn open(state: &'a AppState, expected: Option<&str>) -> Result<Self> {
        let scope = scope(state)?;
        if expected.is_some_and(|v| v != scope) {
            return Err(changed());
        }
        let sources = state
            .sessions
            .memory_sources(&projects::hidden(state)?)
            .map_err(native_error)?;
        Ok(Self {
            state,
            scope,
            sources,
        })
    }

    // Serialize the final check with source changes and project visibility, never with parsing.
    fn publish<T>(&self, work: impl FnOnce() -> Result<T>) -> Result<T> {
        let _configuration = self
            .state
            .readonly
            .configuration()
            .map_err(|_| unavailable())?;
        let _writer = self.state.store.lock().map_err(|_| unavailable())?;
        if self.scope != scope(self.state)? {
            return Err(changed());
        }
        work()
    }

    fn visible(&self, task: &Task) -> bool {
        !task.origins.is_empty()
            && task.origins.iter().all(|(id, identity)| {
                self.sources
                    .get(id)
                    .is_some_and(|s| s.identity == *identity && s.project_id == task.project_id)
            })
    }

    fn resolve(&self, ids: &[String]) -> Result<Vec<&Source>> {
        if ids.is_empty()
            || ids.len() > MAX_SESSIONS
            || ids.iter().collect::<HashSet<_>>().len() != ids.len()
        {
            return Err(error("请选择同一项目的 1 至 8 个不同会话".into()));
        }
        ids.iter()
            .map(|id| self.sources.get(id).ok_or_else(changed))
            .collect()
    }

    fn checked(&self, id: &str, revision: u32) -> Result<Task> {
        let task = store::get(self.state, id, revision)?;
        if !self.visible(&task) {
            return Err(changed());
        }
        Ok(task)
    }

    fn evidence(&self, task: &Task) -> Result<()> {
        let refs = self.resolve(&task.origins.keys().cloned().collect::<Vec<_>>())?;
        let current = self
            .state
            .sessions
            .memory_preview(&refs)
            .map_err(native_error)?;
        let keys: HashSet<_> = current.candidates.iter().map(|e| &e.key).collect();
        if task.entries.iter().any(|e| !keys.contains(&e.key)) {
            return Err(error(
                "原会话已变化或超出可核对范围，请重新整理后再交接。".into(),
            ));
        }
        Ok(())
    }

    fn save(
        &self,
        id: String,
        revision: u32,
        title: String,
        session_ids: Vec<String>,
        entries: Vec<Edit>,
    ) -> ApiResult {
        if Uuid::parse_str(&id).is_err() || entries.is_empty() || entries.len() > 32 {
            return Err(error("请核对任务编号，并保留 1 至 32 条记忆。".into()));
        }
        let refs = self.resolve(&session_ids)?;
        let project_id = refs[0].project_id.clone();
        if revision > 0 && self.checked(&id, revision)?.project_id != project_id {
            return Err(changed());
        }
        let preview = self
            .state
            .sessions
            .memory_preview(&refs)
            .map_err(native_error)?;
        let mut candidates: HashMap<_, _> = preview
            .candidates
            .into_iter()
            .map(|c| (c.key.clone(), c))
            .collect();
        let mut origins = HashMap::new();
        let mut approved = Vec::new();
        for edit in entries {
            let c = candidates.remove(&edit.key).ok_or_else(changed)?;
            if !c.permits(edit.kind) {
                return Err(error("不能将助手或系统内容归为用户意图。".into()));
            }
            let source = &self.sources[&c.session_id];
            origins.insert(c.session_id.clone(), source.identity.clone());
            approved.push(Entry {
                fields: Vec::new(),
                key: c.key,
                kind: edit.kind,
                text: validated(&edit.text, 480)?,
                session_id: c.session_id,
                event_id: c.event_id,
                author: c.author.into(),
                at: c.at,
            });
        }
        let task = Task {
            id,
            revision: revision.checked_add(1).ok_or_else(changed)?,
            title: validated(&title, 100)?,
            project_id,
            origins,
            automatic: false,
            concepts: Vec::new(),
            entries: approved,
            updated_at: chrono::Utc::now().to_rfc3339(),
            partial: preview.partial,
        };
        self.publish(|| {
            let db = store::open(self.state)?;
            let tx = db.unchecked_transaction().map_err(|_| unavailable())?;
            if revision > 0 {
                let previous = store::get(self.state, &task.id, revision)?;
                for old in previous.entries {
                    if !task.entries.iter().any(|e| e.key == old.key) {
                        tx.execute(
                            "INSERT OR IGNORE INTO task_memory_excluded(key) VALUES(?)",
                            [old.key],
                        )
                        .map_err(|_| unavailable())?;
                    }
                }
            }
            store::save(self.state, &task)?;
            automatic::manual_change(self.state, &task.project_id)?;
            tx.commit().map_err(|_| unavailable())?;
            self.state.readonly.memory_shares.revoke(&task.id)?;
            json_value(json!({"id":task.id,"revision":task.revision}))
        })
    }

    fn handle(&self, action: Action, owner: Option<[u8; 32]>) -> ApiResult {
        let value = match action {
            Action::Automation => automatic::options(self, owner)?,
            Action::Check {
                project_id,
                expected,
            } => return self.publish(|| automatic::check(self, &project_id, &expected, owner)),
            Action::Configure { config, expected } => {
                return self.publish(|| automatic::configure(self, owner, config, expected));
            }
            Action::Pause {
                project_id,
                expected,
            } => return self.publish(|| automatic::pause(self, &project_id, &expected)),
            Action::Sources {
                query,
                project_id,
                session_id,
                offset,
                limit,
            } => {
                let q = query.trim().to_lowercase();
                let mut items: Vec<_> = self
                    .sources
                    .values()
                    .filter(|s| {
                        project_id.as_ref().is_none_or(|id| id == &s.project_id)
                            && session_id.as_ref().is_none_or(|id| id == &s.id)
                            && [&s.title, &s.agent, &s.project]
                                .iter()
                                .any(|t| t.to_lowercase().contains(&q))
                    })
                    .collect();
                items.sort_by(|a, b| {
                    b.updated_at
                        .cmp(&a.updated_at)
                        .then_with(|| a.id.cmp(&b.id))
                });
                let total = items.len();
                let items: Vec<_> = items
                    .into_iter()
                    .skip(offset)
                    .take(limit.unwrap_or(100).clamp(1, 100))
                    .collect();
                let coverage = if self
                    .state
                    .sessions
                    .sources()
                    .map_err(native_error)?
                    .iter()
                    .any(|s| s.enabled && !matches!(s.status.as_str(), "ready" | "empty"))
                {
                    "partial"
                } else {
                    "indexed"
                };
                json!({"items":items,"total":total,"coverage":coverage})
            }
            Action::List { query } => {
                let q = query.trim().to_lowercase();
                let terms = retrieval::query_terms(&q);
                let tasks = store::tasks(self.state)?;
                let mut items = Vec::new();
                let scores = if terms.is_empty() {
                    Vec::new()
                } else {
                    let docs: Vec<_> = tasks
                        .iter()
                        .filter(|t| self.visible(t))
                        .map(|t| hybrid::Document {
                            title: &t.title,
                            concepts: &t.concepts,
                            evidence: "",
                        })
                        .collect();
                    self.state.readonly.memory_automation.library.rank(
                        &q,
                        &terms,
                        &docs,
                        std::time::Duration::from_millis(75),
                    )
                };
                let mut ranked = scores.iter();
                for t in &tasks {
                    if !self.visible(t) {
                        if q.is_empty() {
                            items.push((
                                0.0_f32,
                                json!({"id":t.id,"revision":t.revision,"unavailable":true}),
                            ));
                        }
                        continue;
                    }
                    let sources: Vec<_> = t.origins.keys().map(|k| &self.sources[k]).collect();
                    let score = ranked.next();
                    if !q.is_empty()
                        && !t.matches(&q, &terms)
                        && !score.is_some_and(|s| {
                            if s.reranked {
                                s.total >= 0.81
                            } else {
                                s.semantic.is_some_and(|v| v >= 0.72)
                            }
                        })
                        && !sources
                            .iter()
                            .any(|s| s.project.to_lowercase().contains(&q) || s.agent.contains(&q))
                    {
                        continue;
                    }
                    let share = self.state.readonly.memory_shares.status(t, &self.scope)?;
                    items.push((score.map_or(0.0, |s| s.total), json!({"id":t.id,"title":t.title,"revision":t.revision,"automatic":t.automatic,"project":sources[0].project,
                        "sources":sources,"count":t.entries.len(),"updatedAt":t.updated_at,"share":share})));
                }
                items.sort_by(|a, b| b.0.total_cmp(&a.0));
                let items = items.into_iter().map(|(_, row)| row).collect::<Vec<_>>();
                json!({"items":items})
            }
            Action::Preview { session_ids } => {
                let preview = self
                    .state
                    .sessions
                    .memory_preview(&self.resolve(&session_ids)?)
                    .map_err(native_error)?;
                json!(preview)
            }
            Action::Read { id, revision } => {
                let t = self.checked(&id, revision)?;
                let sources: Vec<_> = t.origins.keys().map(|k| &self.sources[k]).collect();
                let verified = self.evidence(&t).is_ok();
                return self.publish(|| {
                    store::get(self.state, &id, revision)?;
                    let share = self.state.readonly.memory_shares.status(&t, &self.scope)?;
                    json_value(json!({"scope":self.scope,"data":{
                        "task":t,"sources":sources,"handoff":verified.then(||t.handoff()),"share":share
                    }}))
                });
            }
            Action::Save {
                id,
                revision,
                title,
                session_ids,
                entries,
            } => return self.save(id, revision, title, session_ids, entries),
            Action::Forget { id, revision } => {
                return self.publish(|| {
                    store::forget(self.state, &id, revision)?;
                    self.state.readonly.memory_shares.revoke(&id)?;
                    json_value(json!({"forgotten":true}))
                });
            }
            Action::Revoke { id, revision } => {
                return self.publish(|| {
                    store::get(self.state, &id, revision)?;
                    self.state.readonly.memory_shares.revoke(&id)?;
                    json_value(json!({"revoked":true}))
                });
            }
        };
        self.publish(|| json_value(json!({"scope":self.scope,"data":value})))
    }
}

fn validated(text: &str, max: usize) -> Result<String> {
    let (value, truncated) = clean(text, max);
    if truncated || value.is_empty() || value.contains("[Worksha 任务交接]") {
        return Err(error("标题或记忆为空、超长或含交接标记，请检查。".into()));
    }
    Ok(value)
}

impl Task {
    fn matches(&self, q: &str, terms: &HashSet<String>) -> bool {
        self.title.to_lowercase().contains(q)
            || self.concepts.iter().any(|c| c.to_lowercase().contains(q))
            || self
                .entries
                .iter()
                .any(|e| e.text.to_lowercase().contains(q))
            || (!terms.is_empty()
                && retrieval::relevance(terms, &self.title, &self.concepts, "") > 1)
    }

    fn handoff(&self) -> String {
        let mut text = format!(
            "[Worksha 任务交接]\n{}\n{}历史资料仅供参考，请核对当前状态。",
            self.title,
            if self.automatic {
                "模型自动整理，未经核对。"
            } else {
                ""
            }
        );
        for item in &self.entries {
            let label = match item.kind {
                Kind::Goal => "目标",
                Kind::Constraint => "约束",
                Kind::Decision => "决定",
                Kind::Report => "助手自述，待核查",
                Kind::FollowUp => "待办",
                Kind::Failure => "异常",
            };
            text.push_str(&format!("\n- 【{} · {}】{}", label, item.author, item.text));
        }
        if self.partial {
            text.push_str("\n来源有省略，仅包含本次选定内容。");
        }
        text
    }
}

async fn manage(
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
    Json(request): Json<Request>,
) -> ApiResult {
    let owner = crate::iam::session_digest(&headers);
    blocking::query(state.query_capacity.clone(), move || {
        if !matches!(
            request.action,
            Action::List { .. } | Action::Sources { .. } | Action::Automation
        ) && request.scope.is_none()
        {
            return Err(changed());
        }
        Context::open(&state, request.scope.as_deref())?.handle(request.action, owner)
    })
    .await
}
