//! Local preflight belongs to a single gateway request. Never checkpoint
//! transient observations or carry them into another tool step.
use super::{CooldownProbe, rejection};
use crate::{
    AppState,
    provider_models::{
        local_catalog,
        loopback::{Endpoint, Offline},
    },
};
use axum::{http::StatusCode, response::Response};
use local_agent_core::{Provider, model_services::policy::RouteDecisionReason as Reason};
use std::{
    collections::{HashMap, HashSet},
    time::Duration,
};
use tokio::time::{Instant, timeout_at};

const CHECK_BUDGET: Duration = Duration::from_millis(150);

#[derive(Default)]
pub(super) struct Checks {
    connections: HashMap<Endpoint, Option<Offline>>,
    catalogs: HashMap<(String, String), Option<HashSet<String>>>,
}

#[derive(Clone, Copy)]
pub(super) enum Unavailable {
    Connection(Offline),
    NotLoaded,
}

impl Checks {
    async fn transport(&mut self, endpoint: Endpoint, deadline: Instant) -> Option<Offline> {
        if let Some(result) = self.connections.get(&endpoint) {
            return *result;
        }
        let result = endpoint.offline(deadline).await;
        self.connections.insert(endpoint, result);
        result
    }

    pub(super) async fn check(
        &mut self,
        state: &AppState,
        target: &Provider,
        probe: Option<&CooldownProbe>,
        deadline: Instant,
    ) -> Option<Unavailable> {
        let endpoint = Endpoint::parse(&target.endpoint)?;
        let until = deadline.min(Instant::now() + CHECK_BUDGET);
        if let Some(failure) = self.transport(endpoint, until).await {
            return Some(Unavailable::Connection(failure));
        }
        // Recovery of a previously unloaded model already owns its catalog
        // check and cooldown. Never double-read it or change that contract.
        if probe.is_some_and(|p| p.unloaded) {
            return None;
        }
        // Only trust the same anonymous catalog that supplied the model.
        // An authenticated or hand-entered model may be invisible in it.
        let source = target.model_catalog.as_ref()?;
        if target.category != "local"
            || target.credential_ref.is_some()
            || source.credential_ref.is_some()
            || source.endpoint != target.endpoint
            || source.protocol != target.protocol
        {
            return None;
        }
        let key = (source.source_url.clone(), source.protocol.clone());
        let ids = match self.catalogs.entry(key) {
            std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
            std::collections::hash_map::Entry::Vacant(entry) => {
                // Discovery constructs its own URL through the provider adapter.
                // Missing, slow or incomplete catalogs never veto a request.
                let ids = timeout_at(until, local_catalog(state, target))
                    .await
                    .ok()
                    .flatten()
                    .filter(|catalog| catalog.source_url == source.source_url)
                    .map(|catalog| catalog.models.into_iter().map(|m| m.id).collect());
                entry.insert(ids)
            }
        };
        (!ids.as_ref()?.contains(&target.model)).then_some(Unavailable::NotLoaded)
    }
}

impl Unavailable {
    pub(super) fn decision(self) -> Reason {
        match self {
            Self::Connection(Offline::Refused) => Reason::LocalConnectionRefused,
            Self::Connection(Offline::Timeout) => Reason::LocalConnectionTimeout,
            Self::NotLoaded => Reason::LocalModelNotLoaded,
        }
    }

    pub(super) fn fallback(self) -> &'static str {
        match self {
            Self::Connection(Offline::Refused) => "local_connection_refused",
            Self::Connection(Offline::Timeout) => "local_connection_timeout",
            Self::NotLoaded => "local_model_not_loaded",
        }
    }

    pub(super) fn response(self) -> Response {
        rejection(
            StatusCode::SERVICE_UNAVAILABLE,
            match self {
                Self::Connection(Offline::Refused) => {
                    "本机模型服务拒绝连接，未发送推理请求。请启动服务后重试"
                }
                Self::Connection(Offline::Timeout) => {
                    "本机模型服务连接超时，未发送推理请求。请检查服务后重试"
                }
                Self::NotLoaded => "本机目录中没有所选模型，未发送推理请求。请加载模型后重试",
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::{
        io::AsyncReadExt,
        net::{TcpListener, TcpSocket},
        time::timeout,
    };

    #[test]
    fn only_validated_loopback_targets_are_checked() {
        for url in [
            "https://localhost.example/v1",
            "https://example.org:443",
            "https://192.168.1.10",
            "http://localhost@192.168.1.10",
            "http://user@localhost",
            "file://localhost/path",
            "http://127.0.0.1/?key=x",
        ] {
            assert!(Endpoint::parse(url).is_none(), "{url}");
        }
        for url in [
            "https://localhost",
            "http://127.0.0.2:2345",
            "http://[::1]/v1",
        ] {
            assert!(Endpoint::parse(url).is_some(), "{url}");
        }
    }

    #[tokio::test]
    async fn local_check_sends_no_data_and_accepts_either_localhost_family() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let url = format!("http://localhost:{port}/v1");
        let mut checks = Checks::default();
        let limit = Instant::now() + Duration::from_secs(1);
        assert_eq!(
            checks
                .transport(Endpoint::parse(&url).unwrap(), limit)
                .await,
            None
        );
        let (mut conn, _) = timeout_at(limit, listener.accept()).await.unwrap().unwrap();
        assert_eq!(
            timeout_at(limit, conn.read_u8())
                .await
                .unwrap()
                .unwrap_err()
                .kind(),
            std::io::ErrorKind::UnexpectedEof
        );
    }

    #[tokio::test]
    async fn silent_loopback_is_bounded_and_rechecked_only_on_a_new_request() {
        // macOS drops SYNs while the socket is bound but not listening.
        // Other kernels can immediately return ECONNREFUSED.
        let socket = TcpSocket::new_v4().unwrap();
        socket.bind("127.0.0.1:0".parse().unwrap()).unwrap();
        let addr = socket.local_addr().unwrap();
        let url = format!("http://{addr}/v1");
        let mut checks = Checks::default();
        let deadline = Instant::now() + CHECK_BUDGET;
        let result = timeout(
            Duration::from_secs(1),
            checks.transport(Endpoint::parse(&url).unwrap(), deadline),
        )
        .await
        .unwrap();
        assert!(matches!(result, Some(Offline::Refused | Offline::Timeout)));
        let listener = socket.listen(8).unwrap();
        assert_eq!(
            checks
                .transport(
                    Endpoint::parse(&format!("http://{addr}/other")).unwrap(),
                    deadline
                )
                .await,
            result
        );
        assert_eq!(
            Checks::default()
                .transport(
                    Endpoint::parse(&url).unwrap(),
                    Instant::now() + CHECK_BUDGET
                )
                .await,
            None
        );
        timeout(Duration::from_secs(1), listener.accept())
            .await
            .unwrap()
            .unwrap();
    }
}
