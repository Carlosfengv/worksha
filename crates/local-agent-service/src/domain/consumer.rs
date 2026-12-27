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
use local_agent_core::{
    domain::{
        self as d,
        facts::{FactKind, FactRecord, query::FactQuery},
    },
    projects::hash,
};
use std::{collections::BTreeSet, path::Path};

pub(crate) struct Scope {
    pub signature: String,
    pub authorization: String,
    pub source_grants: String,
    pub journal_sources: Vec<String>,
    pub journal_access: String,
    pub partial: bool,
    pub native: BTreeSet<String>,
    pub hidden: Vec<String>,
    hidden_paths: Vec<String>,
    views: Vec<SourceView>,
}

impl Scope {
    pub fn capture(state: &AppState) -> Result<Self> {
        let catalog = state.sessions.domain_catalog().checked("unavailable")?;
        let (views, problem) = external_sources(state);
        let mut partial = problem.is_some();
        let mut ids: Vec<_> = catalog.sources.iter().map(|s| s.id.clone()).collect();
        let n = ids.len();
        ids.extend(
            views
                .iter()
                .filter(|v| v.source().status.enabled)
                .map(|v| v.source().id.clone()),
        );
        let mut signatures = vec![];
        let mut permissions = vec![];
        let mut native = BTreeSet::new();
        let mut hidden = vec![];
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
            signatures.push(captured.signature);
            permissions.push(captured.source_signature);
            hidden.extend(captured.hidden);
            partial |= !captured.unavailable.is_empty();
            for status in captured.native_status {
                if status.authorization == d::Authorization::Authorized {
                    partial |= status.coverage != d::Coverage::Complete;
                    if status.coverage != d::Coverage::Unavailable {
                        native.insert(status.source_id);
                    }
                }
            }
            for view in captured.views {
                let status = &view.source().status;
                if status.enabled && status.authorization == d::Authorization::Authorized {
                    partial |=
                        !status.runtime_active || view.state().coverage != d::Coverage::Complete;
                    if status.runtime_active {
                        selected.push(view);
                    }
                }
            }
        }
        hidden.sort();
        hidden.dedup();
        let hidden_paths = crate::projects::hidden(state)
            .checked("unavailable")?
            .into_iter()
            .map(|p| p.path)
            .collect::<Vec<_>>();
        // Bind an outbound approval to the selected sources and their grants.
        // A periodic refresh is not a new grant, and hiding a project narrows
        // the projection without changing the selected recipients.
        let mut grants = std::collections::BTreeMap::new();
        for source in &catalog.sources {
            // A scan can momentarily have no readable records. That must not
            // change the approval or hide stored pictures. Actual reads still
            // use the narrower set of currently available native sources.
            if source.status.enabled
                && source.status.runtime_active
                && source.status.authorization == d::Authorization::Authorized
            {
                grants.insert(
                    &source.id,
                    serde_json::json!([source.provider_key, source.status.grant_revision]),
                );
            }
        }
        for view in &selected {
            let directory_grant = if matches!(view, SourceView::Directory(_)) {
                view.fact_snapshot()
                    .map(|snapshot| &snapshot.identity.grant_revision)
            } else {
                None
            };
            grants.insert(
                &view.source().id,
                serde_json::json!([
                    view.digest(),
                    view.source().status.grant_revision,
                    directory_grant
                ]),
            );
        }
        let journal_sources = grants.keys().map(|id| (*id).clone()).collect();
        let source_grants = hash(&serde_json::json!(grants).to_string());
        let journal_access =
            hash(&serde_json::json!([source_grants, hidden, hidden_paths, problem]).to_string());
        let authorization =
            hash(&serde_json::json!([permissions, hidden_paths, problem]).to_string());
        let signature = hash(&serde_json::json!([authorization, signatures]).to_string());
        Ok(Self {
            signature,
            authorization,
            source_grants,
            journal_sources,
            journal_access,
            partial,
            native,
            hidden,
            hidden_paths,
            views: selected,
        })
    }

    pub fn visible_path(&self, path: &Path) -> bool {
        !self
            .hidden_paths
            .iter()
            .any(|hidden| path.starts_with(hidden))
    }

    pub fn directories(
        &self,
    ) -> impl Iterator<Item = &crate::plugin_host::external::platform::DirectoryView> {
        self.views.iter().filter_map(|v| match v {
            SourceView::Directory(view) => Some(view.as_ref()),
            _ => None,
        })
    }
    pub fn sources(&self) -> Vec<String> {
        self.native
            .iter()
            .cloned()
            .chain(self.views.iter().map(|v| v.source().id.clone()))
            .collect()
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

    pub fn graphs(&self) -> Result<Vec<(&SourceView, Vec<FactRecord>)>> {
        let mut graphs = Vec::new();
        for view in &self.views {
            let legacy = if let SourceView::Legacy(v) = view {
                super::facts::legacy_snapshot(v)?
            } else {
                None
            };
            let Some(snapshot) = view.fact_snapshot().or(legacy.as_ref()) else {
                continue;
            };
            let query = FactQuery {
                product_id: None,
                scope: d::QueryScope {
                    kind: d::ScopeKind::External,
                    source_ids: vec![view.source().id.clone()],
                },
                kind: FactKind::Session,
                project_id: None,
                session_id: None,
                response_id: None,
                snapshot_token: None,
                cursor: None,
            };
            graphs.push((view, snapshot.filtered_graph(&query, &self.hidden)));
        }
        Ok(graphs)
    }
}
