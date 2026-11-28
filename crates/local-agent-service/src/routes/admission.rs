use crate::{AppState, plugin_host::builtin};
use axum::{
    Router,
    extract::{MatchedPath, Request, State},
    http::{Method, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::MethodRouter,
};
use std::{collections::HashMap, sync::Arc};

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
struct Scope {
    owner: Option<&'static str>,
    drain: Option<&'static str>,
}

struct Admission {
    scope: Scope,
    recovery: Option<Method>,
    permanent: bool,
}

#[derive(Default)]
struct Admissions {
    routes: HashMap<&'static str, Admission>,
    prefixes: Vec<(&'static str, Scope)>,
}

/// Registration carries handlers and their admission policy into the same listener.
pub(crate) struct Routes {
    router: Router<AppState>,
    admissions: Admissions,
    scope: Scope,
}

impl Routes {
    pub(crate) fn global() -> Self {
        Self {
            router: Router::new(),
            admissions: Admissions::default(),
            scope: Scope::default(),
        }
    }

    pub(crate) fn owned(owner: &'static str, prefixes: &[&'static str]) -> Self {
        Self::scoped(owner, owner, prefixes)
    }

    pub(crate) fn gateway(owner: &'static str, prefixes: &[&'static str]) -> Self {
        Self::scoped(owner, "gateway", prefixes)
    }

    fn scoped(owner: &'static str, drain: &'static str, prefixes: &[&'static str]) -> Self {
        let scope = Scope {
            owner: Some(owner),
            drain: Some(drain),
        };
        let mut routes = Self::global();
        routes.scope = scope;
        routes
            .admissions
            .prefixes
            .extend(prefixes.iter().map(|prefix| (*prefix, scope)));
        routes
    }

    pub(crate) fn route(self, path: &'static str, router: MethodRouter<AppState>) -> Self {
        self.register(path, router, None, false)
    }

    pub(crate) fn recovery(
        self,
        path: &'static str,
        router: MethodRouter<AppState>,
        method: Method,
    ) -> Self {
        self.register(path, router, Some(method), false)
    }

    pub(crate) fn permanent(self, path: &'static str, router: MethodRouter<AppState>) -> Self {
        self.register(path, router, None, true)
    }

    fn register(
        mut self,
        path: &'static str,
        router: MethodRouter<AppState>,
        recovery: Option<Method>,
        permanent: bool,
    ) -> Self {
        let previous = self.admissions.routes.insert(
            path,
            Admission {
                scope: self.scope,
                recovery,
                permanent,
            },
        );
        assert!(previous.is_none(), "duplicate route admission for {path}");
        self.router = self.router.route(path, router);
        self
    }

    pub(crate) fn merge(mut self, other: Self) -> Self {
        self.router = self.router.merge(other.router);
        for (path, admission) in other.admissions.routes {
            assert!(
                self.admissions.routes.insert(path, admission).is_none(),
                "duplicate route admission for {path}"
            );
        }
        for (prefix, scope) in other.admissions.prefixes {
            if let Some((_, existing)) = self
                .admissions
                .prefixes
                .iter()
                .find(|(existing_prefix, _)| *existing_prefix == prefix)
            {
                assert_eq!(
                    *existing, scope,
                    "conflicting prefix admission for {prefix}"
                );
            } else {
                self.admissions.prefixes.push((prefix, scope));
            }
        }
        self
    }

    pub(crate) fn merge_host(mut self, router: Router<AppState>) -> Self {
        self.router = self.router.merge(router);
        self
    }

    pub(crate) fn body_limit(mut self, bytes: usize) -> Self {
        self.router = self
            .router
            .layer(axum::extract::DefaultBodyLimit::max(bytes));
        self
    }

    pub(super) fn guarded(self, state: AppState, with_fallback: bool) -> Router<AppState> {
        // An explicit fallback survives merging the sibling IAM and capture
        // routers. The implicit Axum fallback can be dropped during a merge.
        let router = if with_fallback {
            self.router.fallback(|| async { StatusCode::NOT_FOUND })
        } else {
            self.router
        };
        router.layer(middleware::from_fn_with_state(
            (state, Arc::new(self.admissions)),
            guard,
        ))
    }
}

async fn guard(
    State((state, admissions)): State<(AppState, Arc<Admissions>)>,
    request: Request,
    next: Next,
) -> Response {
    let admission = request
        .extensions()
        .get::<MatchedPath>()
        .and_then(|path| admissions.routes.get(path.as_str()));
    if admission
        .is_some_and(|rule| rule.permanent || rule.recovery.as_ref() == Some(request.method()))
    {
        return next.run(request).await;
    }
    let scope = admission.map(|rule| rule.scope).unwrap_or_else(|| {
        let path = request.uri().path();
        admissions
            .prefixes
            .iter()
            .filter(|(prefix, _)| path.starts_with(prefix))
            .max_by_key(|(prefix, _)| prefix.len())
            .map(|(_, scope)| *scope)
            .unwrap_or_default()
    });
    builtin::guard_owned(state, request, next, scope.owner, scope.drain).await
}

pub(super) async fn management_fallback(request: Request, next: Next) -> Response {
    let path = request.uri().path();
    if request.extensions().get::<MatchedPath>().is_none()
        && (!path.starts_with("/api/") || path.starts_with("/api/iam/"))
    {
        return StatusCode::NOT_FOUND.into_response();
    }
    next.run(request).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merge_deduplicates_identical_prefix_scopes() {
        let merged = Routes::owned("builtin.providers", &["/api/provider"])
            .merge(Routes::owned("builtin.providers", &["/api/provider"]));
        assert_eq!(merged.admissions.prefixes.len(), 1);
    }

    #[test]
    #[should_panic(expected = "conflicting prefix admission for /api/shared")]
    fn merge_rejects_conflicting_prefix_scopes() {
        let _ = Routes::owned("builtin.providers", &["/api/shared"])
            .merge(Routes::owned("builtin.agents", &["/api/shared"]));
    }
}
