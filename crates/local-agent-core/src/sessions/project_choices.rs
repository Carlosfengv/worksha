use super::{NativeError, NativeResult, NativeSessions, SessionSummary, cursor, unique_files};
use crate::projects::{hash, visibility::HiddenProject};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    path::Path,
};

#[derive(Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SessionProjectQuery {
    pub query: Option<String>,
    pub cursor: Option<String>,
    pub selected_id: Option<String>,
}

#[derive(Clone, Serialize)]
pub struct SessionProject {
    pub id: String,
    pub name: String,
    pub path: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionProjectPage {
    pub items: Vec<SessionProject>,
    pub selected: Option<SessionProject>,
    pub total: usize,
    pub next_cursor: Option<String>,
    pub coverage: &'static str,
    pub as_of: String,
}

impl NativeSessions {
    /// Use the same indexed sessions as the history readers. A partial transcript
    /// can still identify a project, but must never confer routing authority.
    pub fn session_projects(
        &self,
        query: SessionProjectQuery,
        hidden: &[HiddenProject],
        external: &[SessionSummary],
        external_partial: bool,
    ) -> NativeResult<SessionProjectPage> {
        const PAGE_SIZE: usize = 40;
        if query
            .query
            .as_ref()
            .is_some_and(|v| v.chars().count() > 2048)
            || query
                .selected_id
                .as_ref()
                .is_some_and(|v| v.is_empty() || v.chars().count() > 200)
        {
            return Err(NativeError::new("invalid_input", "项目筛选条件无效"));
        }
        let needle = query.query.as_deref().unwrap_or("").trim().to_lowercase();
        let hidden: HashSet<_> = hidden.iter().map(|p| p.id.as_str()).collect();
        let state = self.lock()?;
        let active: HashSet<_> = state
            .sources
            .iter()
            .filter(|s| s.enabled && self.source_active(&s.agent_id))
            .map(|s| s.agent_id.as_str())
            .collect();
        let coverage = if external_partial
            || state
                .sources
                .iter()
                .any(|s| active.contains(s.agent_id.as_str()) && s.status != "ready")
        {
            "partial"
        } else if active.is_empty() && external.is_empty() {
            "not_connected"
        } else {
            "native_history"
        };
        let as_of = state.as_of.clone();
        let mut choices = HashMap::new();
        let mut selected = None;
        let native = unique_files(&state)
            .into_iter()
            .filter(|file| active.contains(file.agent.as_str()))
            .map(|file| &file.summary);
        for session in native.chain(external) {
            let Some(id) = session.project_id.as_deref() else {
                continue;
            };
            if session.project_hidden || hidden.contains(id) || choices.contains_key(id) {
                continue;
            }
            let path = session
                .project_root
                .as_deref()
                .or(session.project_path.as_deref());
            let name = session
                .project_root
                .as_deref()
                .and_then(|root| Path::new(root).file_name()?.to_str())
                .or(session.project_name.as_deref())
                .or(path);
            let Some(name) = name.filter(|n| !n.is_empty()) else {
                continue;
            };
            let choice = SessionProject {
                id: id.into(),
                name: name.into(),
                path: path.map(str::to_owned),
            };
            if query.selected_id.as_deref() == Some(id) {
                selected = Some(choice.clone());
            }
            // A log row can display a subdirectory of the same Git root.
            if needle.is_empty()
                || [
                    Some(name),
                    path,
                    session.project_path.as_deref(),
                    session.project_name.as_deref(),
                ]
                .into_iter()
                .flatten()
                .any(|v| v.to_lowercase().contains(&needle))
            {
                choices.insert(id.to_owned(), choice);
            }
        }
        drop(state);
        let mut items: Vec<_> = choices.into_values().collect();
        items.sort_by_cached_key(|p| (p.name.to_lowercase(), p.path.clone(), p.id.clone()));
        let revision = hash(&serde_json::json!([needle, items]).to_string());
        let offset = cursor(query.cursor.as_deref(), &revision)?;
        let total = items.len();
        if offset > 0 && (offset >= total || !offset.is_multiple_of(PAGE_SIZE)) {
            return Err(NativeError::new("invalid_input", "项目分页位置无效"));
        }
        Ok(SessionProjectPage {
            items: items.into_iter().skip(offset).take(PAGE_SIZE).collect(),
            next_cursor: (offset + PAGE_SIZE < total)
                .then(|| format!("{revision}:{}", offset + PAGE_SIZE)),
            selected,
            total,
            coverage,
            as_of,
        })
    }
}
