//! Read-only consumer scopes reuse published source revisions and project visibility.
//! Building a scope never refreshes an agent, runs a guest, or reads conversations.
use super::{
    query,
    sources::{SourceView, external_sources},
};
use crate::{
    AppState,
    plugin_host::external::{Checked, Result},
};
use local_agent_core::{domain as d, projects::hash};
use std::collections::BTreeSet;

pub(crate) struct Scope {
    pub authorization: String,
    views: Vec<SourceView>,
}

impl Scope {
    pub fn capture(state: &AppState) -> Result<Self> {
        let catalog = state.sessions.domain_catalog().checked("unavailable")?;
        let (views, problem) = external_sources(state);
        let mut ids: Vec<_> = catalog.sources.iter().map(|s| s.id.clone()).collect();
        let n = ids.len();
        ids.extend(
            views
                .iter()
                .filter(|v| v.source().status.enabled)
                .map(|v| v.source().id.clone()),
        );
        let mut permissions = vec![];
        let mut selected = vec![];
        for chunk in ids.chunks(16) {
            let builtins = chunk.iter().filter(|id| ids[..n].contains(id)).count();
            let kind = if builtins == 0 {
                d::ScopeKind::External
            } else if builtins == chunk.len() {
                d::ScopeKind::Builtin
            } else {
                d::ScopeKind::Combined
            };
            let captured = query::capture(
                state,
                &d::UnifiedSessionQuery {
                    scope: d::QueryScope {
                        kind,
                        source_ids: chunk.to_vec(),
                    },
                    filter: Default::default(),
                    snapshot_token: None,
                    cursor: None,
                },
            )?;
            permissions.push(captured.source_signature);
            for view in captured.views {
                let status = &view.source().status;
                if status.enabled
                    && status.runtime_active
                    && status.authorization == d::Authorization::Authorized
                {
                    selected.push(view);
                }
            }
        }
        let hidden_paths = crate::projects::hidden(state)
            .checked("unavailable")?
            .into_iter()
            .map(|p| p.path)
            .collect::<Vec<_>>();
        let authorization =
            hash(&serde_json::json!([permissions, hidden_paths, problem]).to_string());
        Ok(Self {
            authorization,
            views: selected,
        })
    }

    pub fn directories(
        &self,
    ) -> impl Iterator<Item = &crate::plugin_host::external::platform::DirectoryView> {
        self.views.iter().filter_map(|v| match v {
            SourceView::Directory(view) => Some(view.as_ref()),
            _ => None,
        })
    }
    pub fn external_summaries(
        &self,
        ids: &BTreeSet<&str>,
    ) -> Result<Vec<(String, local_agent_core::plugin::platform::HydratedEntity)>> {
        use local_agent_core::plugin::platform::{Authorization, Freshness, HydratedEntity};
        let mut out = vec![];
        for view in &self.views {
            if view.state().freshness != d::Freshness::Current {
                continue;
            }
            for &id in ids {
                let Some(record) = view.session_metadata(id)? else {
                    continue;
                };
                let mut summary = HydratedEntity {
                    authorization: Authorization::Authorized,
                    freshness: Freshness::Current,
                    source_id: Some(view.source().id.clone()),
                    title: (!record.title.is_empty()).then_some(record.title),
                    model: None,
                    activity_state: None,
                    route_hash: None,
                    total_tokens: record.usage.total_tokens.as_ref().map(d::Decimal::value),
                };
                if let SourceView::Directory(directory) = view {
                    let Some(detail) = directory.summary(id) else {
                        continue;
                    };
                    summary = detail;
                } else if let Some(snapshot) = view.fact_snapshot() {
                    summary.model = snapshot
                        .records
                        .iter()
                        .filter_map(|r| match &r.value {
                            d::facts::FactCandidate::Response(response)
                                if response.session_ref == id =>
                            {
                                Some((
                                    response.occurred_at.as_deref().and_then(d::timestamp),
                                    response.model.as_ref()?,
                                ))
                            }
                            _ => None,
                        })
                        .max_by_key(|(time, _)| *time)
                        .map(|(_, model)| model.clone());
                }
                out.push((id.to_owned(), summary));
            }
        }
        Ok(out)
    }
}
