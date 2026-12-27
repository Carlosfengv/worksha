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

mod activity;
mod aliases;
#[cfg(target_os = "macos")]
mod assets;
mod automatic;
mod bge;
mod commands;
mod confidence;
mod decisions;
mod e5;
mod grounding;
mod handoff;
mod highlights;
mod history;
mod hybrid;
mod injection;
mod intent;
mod lifetime;
mod maintenance;
mod mcp;
mod models;
mod multilingual;
mod resident;
mod retrieval;
mod scope;
mod startup;
pub(crate) use automatic::{Automation, Organization, run};
pub(crate) use injection::{Injection, inject};
mod store;
mod workspace;
pub(crate) use mcp::{Shares, mcp_routes};
pub(crate) use models::Models;
pub(crate) const PLUGIN: &str = "builtin.task-memory";
type Failure = (StatusCode, Json<Value>);
type Result<T> = std::result::Result<T, Failure>;

pub(crate) fn routes() -> crate::routes::Routes {
    crate::routes::Routes::owned(PLUGIN, &["/api/task-memory"])
        .route("/api/task-memory", post(manage))
        .route("/api/task-memory/models", post(models::manage))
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
    ProjectMemory {
        project_id: String,
        guides: bool,
        task: Option<decisions::Version>,
    },
    List {
        query: String,
    },
    Highlights {
        versions: Vec<decisions::Version>,
    },
    Sources {
        query: String,
        project_id: Option<String>,
        session_id: Option<String>,
        #[serde(default)]
        offset: usize,
        limit: Option<usize>,
    },
    Automation {
        session_id: Option<String>,
        initial_project: Option<String>,
        #[serde(default)]
        wait_for_startup: bool,
    },
    SessionActivity {
        session_id: String,
    },
    RetryRemember {
        session_id: String,
        token: String,
    },
    Feedback(activity::Rating),
    MarkUnrelated(activity::Occurrence),
    SetAutomaticUse {
        id: String,
        revision: u32,
        stamp: Option<String>,
        paused: bool,
    },
    ClearFeedback {
        id: String,
        revision: u32,
        token: String,
    },
    MakeTemporary {
        session_id: String,
    },
    Check {
        project_id: String,
        expected: String,
    },
    Configure {
        config: automatic::Config,
        expected: Option<String>,
        #[serde(default)]
        persistent: bool,
        #[serde(default)]
        reprocess_history: bool,
    },
    Pause {
        project_id: String,
        expected: String,
    },
    Preview {
        session_ids: Vec<String>,
    },
    Save(Draft),
    Merge {
        id: String,
        revision: u32,
        replaces: decisions::Version,
    },
    Withdraw {
        id: String,
        revision: u32,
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

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Draft {
    id: String,
    revision: u32,
    title: String,
    session_ids: Vec<String>,
    entries: Vec<Edit>,
    replaces: Option<decisions::Version>,
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Edit {
    key: String,
    kind: Kind,
    text: String,
}

#[derive(Clone, Serialize, Deserialize, PartialEq)]
struct Field {
    key: String,
    text: String,
}

#[derive(Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
struct Entry {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    valid_through: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    fingerprint: Option<String>,
    #[serde(default)]
    corrected_format: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    corrected: bool,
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

#[derive(Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
struct Task {
    // Persisted only in SQLite. Never serialize local indexes into handoffs.
    #[serde(default, skip_serializing)]
    outline: Option<handoff::Outline>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    topic: Option<history::Topic>,
    #[serde(skip)]
    auto_use: store::AutomaticUse,
    id: String,
    revision: u32,
    updated_at: String,
    title: String,
    project_id: String,
    origins: HashMap<String, String>,
    entries: Vec<Entry>,
    #[serde(default)]
    automatic: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    saved_via: Option<commands::SavedVia>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    review: Option<decisions::Review>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    retirement: Option<decisions::Retirement>,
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
    (
        StatusCode::SERVICE_UNAVAILABLE,
        Json(json!({"message":"任务记忆暂不可用，请刷新核对结果。"})),
    )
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
    temporary_count: usize,
}

impl<'a> Context<'a> {
    fn open(state: &'a AppState, expected: Option<&str>) -> Result<Self> {
        let scope = scope(state)?;
        if expected.is_some_and(|v| v != scope) {
            return Err(changed());
        }
        let mut sources = state
            .sessions
            .memory_sources(&projects::hidden(state)?)
            .map_err(native_error)?;
        let temporary = store::temporary(state)?;
        for source in sources.values_mut() {
            source.temporary = temporary.contains(&source.identity);
        }
        Ok(Self {
            temporary_count: temporary.len(),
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
        // Markers only grow. Fence reads and releases that began before a session opted out.
        let count: i64 = store::open(self.state)?
            .query_row("SELECT count(*) FROM task_memory_temporary", [], |r| {
                r.get(0)
            })
            .map_err(|_| unavailable())?;
        if count != self.temporary_count as i64 || self.scope != scope(self.state)? {
            return Err(changed());
        }
        work()
    }

    fn visible(&self, task: &Task) -> bool {
        !task.origins.is_empty()
            && task.origins.iter().all(|(id, identity)| {
                self.sources.get(id).is_some_and(|s| {
                    !s.temporary && s.identity == *identity && s.project_id == task.project_id
                })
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
            .map(|id| {
                self.sources
                    .get(id)
                    .filter(|s| !s.temporary)
                    .ok_or_else(changed)
            })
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
        self.check_evidence(task, None).map(|_| ())
    }

    /// A single page may cite one long conversation in several cards. The
    /// excerpt budget is per source. Keep only its verified keys, scoped to
    /// this read and the final authorization check in publish().
    fn page_verifier(&self) -> impl FnMut(&Task) -> bool {
        let mut keys = HashMap::<(String, bool), Option<HashSet<String>>>::new();
        move |task| {
            if !self.visible(task) || task.origins.len() > MAX_SESSIONS {
                return false;
            }
            if task.saved_via.is_some() {
                return self.evidence(task).is_ok();
            }
            for id in task.origins.keys() {
                let current = keys
                    .entry((id.clone(), task.topic.is_some()))
                    .or_insert_with(|| {
                        let refs = [&self.sources[id]];
                        let view = if task.topic.is_some() {
                            self.state.sessions.memory_history(&refs)
                        } else {
                            self.state.sessions.memory_preview(&refs)
                        }
                        .ok()?;
                        if !view.temporary.is_empty() {
                            return None;
                        }
                        Some(view.candidates.into_iter().map(|entry| entry.key).collect())
                    });
                if current.is_none() {
                    return false;
                }
            }
            task.entries.iter().all(|e| {
                task.origins.contains_key(&e.session_id)
                    && keys
                        .get(&(e.session_id.clone(), task.topic.is_some()))
                        .and_then(Option::as_ref)
                        .is_some_and(|k| k.contains(&e.key))
            })
        }
    }

    fn check_evidence(
        &self,
        task: &Task,
        work: Option<&HashSet<&str>>,
    ) -> Result<local_agent_core::sessions::task_memory::Preview> {
        let refs = self.resolve(&task.origins.keys().cloned().collect::<Vec<_>>())?;
        let current = if task.topic.is_some() {
            self.state.sessions.memory_history(&refs)
        } else if let Some(keys) = work {
            self.state.sessions.memory_handoff(&refs, keys)
        } else if let [source] = refs.as_slice()
            && task.saved_via.is_some()
        {
            self.state.sessions.memory_review(source)
        } else {
            self.state.sessions.memory_preview(&refs)
        }
        .map_err(native_error)?;
        let keys: HashSet<_> = current.candidates.iter().map(|e| &e.key).collect();
        if !current.temporary.is_empty() || task.entries.iter().any(|e| !keys.contains(&e.key)) {
            return Err(error(
                "原会话已变化或超出可核对范围，请重新整理后再交接。".into(),
            ));
        }
        Ok(current)
    }

    fn save(&self, draft: Draft) -> ApiResult {
        let Draft {
            id,
            revision,
            title,
            session_ids,
            entries,
            replaces,
        } = draft;
        if Uuid::parse_str(&id).is_err() || entries.is_empty() || entries.len() > 32 {
            return Err(error("请核对任务编号，并保留 1 至 32 条记忆。".into()));
        }
        let refs = self.resolve(&session_ids)?;
        let project_id = refs[0].project_id.clone();
        if revision > 0 && self.checked(&id, revision)?.project_id != project_id {
            return Err(changed());
        }
        let historical = revision > 0 && self.checked(&id, revision)?.topic.is_some();
        let preview = if historical {
            self.state.sessions.memory_history(&refs)
        } else if let [source] = refs.as_slice()
            && revision > 0
            && self.checked(&id, revision)?.saved_via.is_some()
        {
            self.state.sessions.memory_review(source)
        } else {
            self.state.sessions.memory_preview(&refs)
        }
        .map_err(native_error)?;
        if !preview.temporary.is_empty() {
            return Err(error("临时会话不能加入记忆。".into()));
        }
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
                valid_through: lifetime::deadline(&edit.text, c.at.as_deref()),
                fingerprint: if edit.text == c.text && edit.kind == Kind::Decision {
                    maintenance::fingerprint(&c, &source.agent)
                } else {
                    None
                },
                corrected_format: false,
                corrected: false,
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
        let mut task = Task {
            topic: historical.then(history::Topic::default),
            outline: None,
            auto_use: Default::default(),
            retirement: None,
            id,
            revision: revision.checked_add(1).ok_or_else(changed)?,
            title: validated(&title, 100)?,
            project_id,
            origins,
            automatic: false,
            saved_via: None,
            review: None,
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
                commands::pending::retire(&tx, &previous)?;
                let active = decisions::previous(self, &previous)?;
                if active.as_ref().map(decisions::Version::from) != replaces {
                    return Err(changed());
                }
                maintenance::preserve(&mut task, &previous);
                for entry in &mut task.entries {
                    if let Some(old) = previous.entries.iter().find(|old| old.key == entry.key) {
                        entry.corrected = old.corrected || old.text != entry.text;
                    }
                }
                if let Some(old) = active {
                    if !task.has_current_user() {
                        return Err(changed());
                    }
                    maintenance::correction(&mut task, &old);
                    commands::pending::retire(&tx, &old)?;
                    decisions::retire(self.state, old, decisions::Retirement::Superseded)?;
                }
                if previous.title == task.title
                    && previous.entries.len() == task.entries.len()
                    && previous
                        .entries
                        .iter()
                        .zip(&task.entries)
                        .all(|(a, b)| a.key == b.key && a.text == b.text)
                {
                    task.concepts = previous.concepts;
                }
                for old in previous.entries {
                    if !task.entries.iter().any(|e| e.key == old.key) {
                        store::exclude(&tx, &old.key)?;
                    }
                }
            }
            commands::pending::retire(&tx, &task)?;
            store::save(self.state, &task)?;
            automatic::manual_change(self.state, &task.project_id)?;
            tx.commit().map_err(|_| unavailable())?;
            self.state.readonly.memory_shares.revoke(&task.id)?;
            json_value(json!({"id":task.id,"revision":task.revision}))
        })
    }

    fn handle(&self, action: Action, owner: Option<[u8; 32]>) -> ApiResult {
        let value = match action {
            Action::ProjectMemory {
                project_id,
                guides,
                task,
            } => return workspace::read(self, &project_id, guides, task),
            Action::Automation {
                session_id,
                initial_project,
                ..
            } => {
                let mut data = automatic::options(self, owner, session_id.as_deref())?;
                if session_id.is_none()
                    && let Some(id) = initial_project
                {
                    startup::attach(self, &id, &mut data)?;
                }
                data
            }
            Action::SessionActivity { session_id } => activity::session(self, owner, &session_id)?,
            Action::RetryRemember { session_id, token } => {
                return commands::retry(self, owner, &session_id, &token);
            }
            Action::Feedback(rating) => return activity::rate(self, rating),
            Action::MarkUnrelated(value) => return activity::mark_unrelated(self, value),
            Action::SetAutomaticUse {
                id,
                revision,
                stamp,
                paused,
            } => return store::set_automatic_use(self, &id, revision, stamp, paused),
            Action::ClearFeedback {
                id,
                revision,
                token,
            } => {
                return self.publish(|| {
                    let task = self.checked(&id, revision)?;
                    activity::clear(self, &task, &token)
                });
            }
            Action::MakeTemporary { session_id } => {
                let source = self.sources.get(&session_id).ok_or_else(changed)?;
                return self.publish(|| {
                    store::mark_temporary(self.state, source)?;
                    json_value(json!({"temporary":true}))
                });
            }
            Action::Check {
                project_id,
                expected,
            } => return self.publish(|| automatic::check(self, &project_id, &expected, owner)),
            Action::Configure {
                config,
                expected,
                persistent,
                reprocess_history,
            } => {
                return self.publish(|| {
                    automatic::configure(
                        self,
                        owner,
                        config,
                        expected,
                        persistent,
                        reprocess_history,
                    )
                });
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
                        !s.temporary
                            && project_id.as_ref().is_none_or(|id| id == &s.project_id)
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
            Action::Highlights { versions } => return highlights::page(self, versions),
            Action::List { query } => {
                let q = query.trim().to_lowercase();
                let terms = retrieval::query_terms(&q);
                let tasks = store::tasks(self.state)?;
                let mut items = Vec::new();
                let (states, pending) = history::policy::library(self, &tasks);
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
                    if !docs.is_empty() {
                        self.state.readonly.memory_models.request(false);
                    }
                    self.state.readonly.memory_automation.library.rank(
                        &q,
                        &terms,
                        &docs,
                        std::time::Duration::from_millis(75),
                    )
                };
                let mut ranked = scores.iter();
                let day = maintenance::today();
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
                    // Preserve chronological listing without a search query.
                    let rank = score.map_or(0.0, |s| s.total - lifetime::search_penalty(t, day));
                    items.push((rank, json!({"id":t.id,"title":t.title,"revision":t.revision,"automatic":t.automatic,"review":t.review,"project":sources[0].project,
                        "projectState":states.get(&t.id),"knowledgeSection":t.knowledge_section(&sources),
                        "historical":t.automatic&&t.topic.is_some(),"repositoryCitations":t.topic.as_ref().is_some_and(history::Topic::grounded),"supportOrder":t.topic.as_ref().map(history::Topic::support_order),"sources":sources,"count":t.entries.len(),"group":highlights::group(t,day),"autoUse":t.auto_use,"savedVia":t.saved_via,
                        "category":highlights::category(t,day),"historyReason":highlights::history_reason(t,day),
                        "progressState":t.progress_state(day),
                        "sourceAt":t.entries.iter().filter(|e|e.author=="用户").filter_map(|e|e.at.as_deref()).max(),
                        "expiredCount":t.expired_keys(day).len(),"updatedAt":t.updated_at,"share":share})));
                }
                items.sort_by(|a, b| b.0.total_cmp(&a.0));
                let items = items.into_iter().map(|(_, row)| row).collect::<Vec<_>>();
                let mut response = json!({"items":items});
                if !pending.is_empty() {
                    response["verificationPending"] = json!(pending);
                }
                response
            }
            Action::Preview { session_ids } => {
                let preview = self
                    .state
                    .sessions
                    .memory_preview(&self.resolve(&session_ids)?)
                    .map_err(native_error)?;
                if !preview.temporary.is_empty() {
                    return Err(error("临时会话不能加入记忆。".into()));
                }
                json!(preview)
            }
            Action::Read { id, revision } => {
                let mut t = self.checked(&id, revision)?;
                // Resolve pre-existing documents without rewriting their revision.
                for e in &mut t.entries {
                    if e.valid_through.is_none() {
                        e.valid_through = lifetime::deadline(&e.text, e.at.as_deref());
                    }
                }
                let sources: Vec<_> = t.origins.keys().map(|k| &self.sources[k]).collect();
                let verified = self.evidence(&t).is_ok();
                let day = maintenance::today();
                let discussion = t.historical_discussion();
                if (discussion
                    || !verified
                    || t.auto_use.paused
                    || t.review == Some(decisions::Review::Withdrawn)
                    || !t.expired_keys(day).is_empty())
                    && let Some(topic) = &mut t.topic
                {
                    topic.hide_explanations();
                }
                return self.publish(|| {
                    let auto_use = store::get(self.state, &id, revision)?.auto_use;
                    let facts = if verified && !auto_use.paused { history::project_facts(self, &t) } else { None };
                    let project_state = if verified && !auto_use.paused && t.topic.is_some() {
                        history::policy::library(self,&store::tasks(self.state)?).0.remove(&id)
                    } else {None};
                    if let Some(topic)=&mut t.topic {
                        topic.strip_check();
                        if facts.as_ref().is_some_and(|f| f["relation"]=="inconsistent") {
                            topic.hide_explanations();
                        }
                    }
                    let expired = t.expired_keys(day);
                    let share = self.state.readonly.memory_shares.status(&t, &self.scope)?;
                    let preference=maintenance::preference(self,&t)?;
                    let feedback=activity::history(self,&t)?;
                    let previous = decisions::previous(self, &t)?.map(|p| json!({
                        "id":p.id, "revision":p.revision,"title":p.title,
                        "retain":maintenance::retained(&p,&t).map(|v| v.into_iter().map(|e| e.text).collect::<Vec<_>>()),
                        "text":p.entries.iter().filter(|e| e.author=="用户" && !p.expired(e,maintenance::today())).map(|e| &e.text).collect::<Vec<_>>()
                    }));
                    json_value(json!({"scope":self.scope,"data":{
                        "task":t,"projectState":project_state,"projectFacts":facts,"discussion":discussion,
                        "amendments":if verified && !auto_use.paused {t.amendments()}else{vec![]},"autoUse":auto_use,"previous":previous,"preference":preference,"feedback":feedback,"expiredKeys":expired,
                        "category":highlights::category(&t,day),"historyReason":highlights::history_reason(&t,day),
                        "inactiveReasons":t.entries.iter().filter_map(|e| t.inactive_reason(e, day).map(|r| (&e.key,r))).collect::<HashMap<_,_>>(),
                        "sources":sources,"handoff":(verified && expired.len()!=t.entries.len()).then(||t.handoff()),"share":share
                    }}))
                });
            }
            Action::Save(draft) => return self.save(draft),
            Action::Merge {
                id,
                revision,
                replaces,
            } => return maintenance::merge(self, &id, revision, replaces),
            Action::Withdraw { id, revision } => {
                return self.publish(|| {
                    let t = self.checked(&id, revision)?;
                    let db = store::open(self.state)?;
                    let tx = db.unchecked_transaction().map_err(|_| unavailable())?;
                    automatic::manual_change(self.state, &t.project_id)?;
                    commands::pending::retire(&tx, &t)?;
                    let version =
                        decisions::retire(self.state, t, decisions::Retirement::Withdrawn)?;
                    tx.commit().map_err(|_| unavailable())?;
                    json_value(json!(version))
                });
            }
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
        let day = maintenance::today();
        if self.entries.iter().all(|e| self.expired(e, day)) {
            return "记忆已过期，请重新核对。".into();
        }
        let mut text = format!(
            "[Worksha 任务交接]\n{}\n{}历史资料仅供参考，请核对当前状态。",
            self.title,
            if self.review == Some(decisions::Review::Withdrawn) {
                "已撤销，不再自动使用。"
            } else if self.automatic {
                "模型自动整理，未经核对。"
            } else {
                ""
            }
        );
        let discussion = self.historical_discussion();
        let amendments = self.amendments();
        let replaced = |key: &str| amendments.iter().any(|(old, _)| *old == key);
        let latest = |key: &str| amendments.iter().any(|(_, new)| *new == key);
        if !amendments.is_empty() {
            text.push_str("\n【当前要求 · 仅替代同一属性，尚未验证实现】");
            for item in &self.entries {
                if latest(&item.key) && !replaced(&item.key) {
                    text.push_str(&format!("\n- 用户最新要求 · {}", item.text));
                }
            }
            for item in &self.entries {
                if replaced(&item.key)
                    && let Some(remainder) = item.handoff_requirement()
                {
                    text.push_str(&format!("\n- 【仍需保留的要求】{remainder}"));
                }
            }
        }
        let mut remaining = !amendments.is_empty();
        for item in self.entries.iter().filter(|e| !self.expired(e, day)) {
            if replaced(&item.key) || latest(&item.key) {
                continue;
            }
            if remaining {
                text.push_str("\n【其余原话 · 待核实，实施情况未知】");
                remaining = false;
            }
            let label = match item.kind {
                Kind::Goal => "目标",
                Kind::Constraint => "约束",
                Kind::Decision if discussion => "讨论原话，尚未定案",
                Kind::Decision if self.automatic && self.topic.is_some() => "历史要求，待核实",
                Kind::Decision => "决定",
                Kind::Report => "助手自述，待核查",
                Kind::FollowUp => "待办",
                Kind::Failure => "异常",
            };
            text.push_str(&format!("\n- 【{} · {}】{}", label, item.author, item.text));
        }
        if !amendments.is_empty() {
            text.push_str(&format!(
                "\n【历史变更 · {} 处旧值已省略，不再沿用。原值请标为未知】",
                amendments.len()
            ));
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
    // WKWebView may suspend page timers during launch. Pace only follow-up
    // reads here, before taking a query permit or opening an authorized view.
    if matches!(
        request.action,
        Action::Automation {
            session_id: None,
            initial_project: Some(_),
            wait_for_startup: true,
        }
    ) {
        let _ = tokio::time::timeout(
            std::time::Duration::from_millis(900),
            state.readonly.memory_automation.restored.notified(),
        )
        .await;
    }
    // Checks already serialize in publish(). Wait asynchronously before
    // consuming a shared query slot. Validate every caller's own scope and
    // grant even if the project already has a check waiting in the scheduler.
    let admission = if matches!(request.action, Action::Check { .. }) {
        let gate = state.readonly.memory_automation.check_admission.clone();
        Some(
            tokio::time::timeout(std::time::Duration::from_secs(3), gate.lock_owned())
                .await
                .map_err(|_| unavailable())?,
        )
    } else {
        None
    };
    blocking::query(state.query_capacity.clone(), move || {
        let _admission = admission;
        if !matches!(
            request.action,
            Action::List { .. }
                | Action::Sources { .. }
                | Action::Automation { .. }
                | Action::SessionActivity { .. }
        ) && request.scope.is_none()
        {
            return Err(changed());
        }
        Context::open(&state, request.scope.as_deref())?.handle(request.action, owner)
    })
    .await
}
