use super::{
    Actor, Audience, Failure, SESSION_LIFETIME, busy, failure, login_required, session_digest,
};
use crate::AppState;
use axum::{
    Extension, Json,
    extract::State,
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
};
use local_agent_core::iam::{
    member_gateway::{MODEL_PREFIX, PublishedService},
    normalize_username,
};
use reqwest::{Client as Http, Url};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    collections::HashSet,
    net::IpAddr,
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::sync::Mutex;
use zeroize::Zeroizing;

pub(crate) mod binding;

// A desktop IAM login, when required locally, owns the remote session.
type LocalScope = Option<[u8; 32]>;

#[derive(Default)]
pub(super) struct Client {
    active: Arc<Mutex<Option<Connection>>>,
}

impl Client {
    pub(super) async fn disconnect(&self, scope: LocalScope) {
        let mut active = self.active.lock().await;
        if active
            .as_ref()
            .is_some_and(|account| account.scope == scope)
        {
            *active = None;
        }
    }
}

struct Connection {
    generation: uuid::Uuid,
    scope: LocalScope,
    origin: Url,
    http: Http,
    account_id: String,
    username: String,
    display_name: String,
    tokens: Option<MemberTokens>,
    expires: Instant,
}
struct MemberTokens {
    catalog: Zeroizing<String>,
    gateway: Zeroizing<String>,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub(crate) enum Action {
    ClientLogin {
        endpoint: String,
        username: String,
        password: String,
    },
    ClientDisconnect,
}

#[derive(Serialize)]
#[serde(
    tag = "state",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
enum View<'a> {
    Disconnected,
    Expired {
        endpoint: &'a str,
        username: &'a str,
    },
    Unavailable {
        endpoint: &'a str,
        display_name: &'a str,
    },
    Connected {
        endpoint: &'a str,
        display_name: &'a str,
        services: Vec<Published>,
    },
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct LoginReply {
    account: Member,
    session: String,
    gateway_key: String,
    expires_in: u64,
}

#[derive(Serialize)]
struct Credentials<'a> {
    username: &'a str,
    password: &'a str,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Member {
    id: String,
    display_name: String,
}

#[derive(Deserialize)]
struct Catalog {
    services: Vec<PublishedService>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Published {
    #[serde(flatten)]
    service: PublishedService,
    binding_target_id: String,
}

fn local_scope(
    actor: Option<Extension<Actor>>,
    headers: &HeaderMap,
) -> Result<LocalScope, Failure> {
    match actor {
        Some(_) => session_digest(headers).map(Some).ok_or_else(login_required),
        None => Ok(None),
    }
}

fn no_store(value: impl Serialize) -> Response {
    ([(header::CACHE_CONTROL, "no-store")], Json(value)).into_response()
}

fn endpoint(raw: &str) -> Option<Url> {
    let raw = raw.trim();
    if raw.len() > 512 || raw.chars().any(char::is_control) {
        return None;
    }
    let url = Url::parse(raw).ok()?;
    let host = url.host_str()?;
    let loopback = host
        .trim_matches(['[', ']'])
        .parse::<IpAddr>()
        .is_ok_and(|ip| ip.is_loopback());
    let safe_transport = url.scheme() == "https" || url.scheme() == "http" && loopback;
    (safe_transport
        && url.port() != Some(0)
        && url.path() == "/"
        && url.username().is_empty()
        && url.password().is_none()
        && url.query().is_none()
        && url.fragment().is_none())
    .then_some(url)
}

fn good_label(value: &str, max_chars: usize) -> bool {
    !value.trim().is_empty()
        && value.chars().count() <= max_chars
        && !value.chars().any(char::is_control)
}

fn valid_catalog(value: &Catalog) -> bool {
    let mut ids = HashSet::new();
    value.services.len() <= 64
        && value.services.iter().all(|service| {
            let daily = &service.daily_quota;
            let charged = daily
                .used
                .saturating_add(daily.reserved)
                .saturating_add(daily.uncertain);
            uuid::Uuid::parse_str(&service.id).is_ok_and(|id| id.to_string() == service.id)
                && ids.insert(&service.id)
                && service.model.strip_prefix(MODEL_PREFIX) == Some(service.id.as_str())
                && good_label(&service.name, 80)
                && service.capabilities.validate().is_ok()
                && daily.limit > 0
                && [daily.limit, daily.used, daily.reserved, daily.uncertain]
                    .iter()
                    .all(|&amount| amount <= 9_007_199_254_740_991)
                && daily.remaining == daily.limit.saturating_sub(charged)
                && chrono::DateTime::parse_from_rfc3339(&daily.resets_at).is_ok()
        })
}

async fn body<T: DeserializeOwned>(mut response: reqwest::Response, limit: usize) -> Option<T> {
    let mut bytes = Zeroizing::new(Vec::new());
    while let Some(chunk) = response.chunk().await.ok()? {
        if chunk.len() > limit - bytes.len() {
            return None;
        }
        bytes.extend_from_slice(&chunk);
    }
    serde_json::from_slice(bytes.as_slice()).ok()
}

fn login_failed(status: StatusCode) -> Failure {
    match status {
        StatusCode::UNAUTHORIZED => {
            failure(status, "iam_client_credentials", "远端账号或密码不正确")
        }
        StatusCode::FORBIDDEN => failure(
            status,
            "iam_client_denied",
            "远端网关拒绝登录，请核对成员身份和连接地址",
        ),
        StatusCode::NOT_FOUND => failure(status, "iam_client_disabled", "该地址未提供成员登录入口"),
        StatusCode::TOO_MANY_REQUESTS => failure(
            status,
            "iam_client_rate_limit",
            "远端网关登录次数过多，请稍后重试",
        ),
        _ => failure(
            StatusCode::BAD_GATEWAY,
            "iam_client_unavailable",
            "远端网关暂时无法完成登录",
        ),
    }
}

async fn login(
    scope: LocalScope,
    address: String,
    username: String,
    password: String,
) -> Result<Connection, Failure> {
    let password = Zeroizing::new(password);
    let origin = endpoint(&address).ok_or_else(|| {
        failure(
            StatusCode::BAD_REQUEST,
            "iam_client_address",
            "请输入 HTTPS 或本机回环地址",
        )
    })?;
    let username = normalize_username(&username).map_err(|_| {
        failure(
            StatusCode::BAD_REQUEST,
            "iam_client_credentials",
            "请输入有效的成员登录名",
        )
    })?;
    if password.is_empty() || password.len() > 256 {
        return Err(failure(
            StatusCode::BAD_REQUEST,
            "iam_client_credentials",
            "请输入有效的成员密码",
        ));
    }
    let transport_failure = || {
        failure(
            StatusCode::BAD_GATEWAY,
            "iam_client_transport",
            "无法安全连接远端网关，请核对地址或证书",
        )
    };
    let http = Http::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(4))
        .build()
        .map_err(|_| transport_failure())?;
    let login_url = origin
        .join("iam/v1/auth/login")
        .map_err(|_| transport_failure())?;
    let started = Instant::now();
    let reply = http
        .post(login_url)
        .timeout(Duration::from_secs(4))
        .json(&Credentials {
            username: &username,
            password: password.as_str(),
        })
        .send()
        .await
        .map_err(|_| transport_failure())?;
    if reply.status() != StatusCode::OK {
        return Err(login_failed(reply.status()));
    }
    let invalid = || {
        failure(
            StatusCode::BAD_GATEWAY,
            "iam_client_response",
            "远端网关返回了无效的登录数据",
        )
    };
    let reply: LoginReply = body(reply, 4096).await.ok_or_else(invalid)?;
    let tokens = MemberTokens {
        catalog: Zeroizing::new(reply.session),
        gateway: Zeroizing::new(reply.gateway_key),
    };
    let valid = |token: &str, audience: Audience| {
        token
            .strip_prefix(audience.prefix())
            .is_some_and(|key| key.len() == 64 && key.bytes().all(|byte| byte.is_ascii_hexdigit()))
    };
    if !valid(&tokens.catalog, Audience::MemberCatalog)
        || !valid(&tokens.gateway, Audience::MemberMessages)
        || !local_agent_core::providers::operations::valid_id(&reply.account.id)
        || !(1..=SESSION_LIFETIME.as_secs()).contains(&reply.expires_in)
        || !good_label(&reply.account.display_name, 64)
    {
        return Err(invalid());
    }
    Ok(Connection {
        generation: uuid::Uuid::new_v4(),
        scope,
        origin,
        http,
        account_id: reply.account.id,
        username,
        display_name: reply.account.display_name,
        tokens: Some(tokens),
        expires: started + Duration::from_secs(reply.expires_in),
    })
}

impl Connection {
    async fn catalog(&mut self) -> Option<Catalog> {
        if Instant::now() >= self.expires {
            self.tokens = None;
        }
        if let Some(tokens) = &self.tokens
            && let Ok(catalog) = self.origin.join("iam/v1/catalog")
            && let Ok(reply) = self
                .http
                .get(catalog)
                .timeout(Duration::from_secs(4))
                .bearer_auth(tokens.catalog.as_str())
                .send()
                .await
        {
            if reply.status() == StatusCode::UNAUTHORIZED {
                self.tokens = None;
            } else if reply.status() == StatusCode::OK
                && let Some(catalog) = body::<Catalog>(reply, 256 * 1024).await
                && valid_catalog(&catalog)
            {
                return Some(catalog);
            }
        }
        None
    }

    async fn view(&mut self) -> View<'_> {
        if let Some(catalog) = self.catalog().await {
            return View::Connected {
                endpoint: self.origin.as_str(),
                display_name: &self.display_name,
                services: catalog
                    .services
                    .into_iter()
                    .map(|service| Published {
                        binding_target_id: self.binding_target_id(&service.id),
                        service,
                    })
                    .collect(),
            };
        }
        if self.tokens.is_none() {
            View::Expired {
                endpoint: self.origin.as_str(),
                username: &self.username,
            }
        } else {
            View::Unavailable {
                endpoint: self.origin.as_str(),
                display_name: &self.display_name,
            }
        }
    }
}

pub(crate) async fn view(
    State(state): State<AppState>,
    actor: Option<Extension<Actor>>,
    headers: HeaderMap,
) -> Result<Response, Failure> {
    let scope = local_scope(actor, &headers)?;
    let mut active = state.iam.client.active.try_lock().map_err(|_| busy())?;
    let view = match active.as_mut().filter(|account| account.scope == scope) {
        Some(account) => account.view().await,
        None => View::Disconnected,
    };
    Ok(no_store(view))
}

pub(crate) async fn action(
    State(state): State<AppState>,
    actor: Option<Extension<Actor>>,
    headers: HeaderMap,
    Json(input): Json<Action>,
) -> Result<Response, Failure> {
    let scope = local_scope(actor, &headers)?;
    let client = &state.iam.client;
    match input {
        Action::ClientLogin {
            endpoint,
            username,
            password,
        } => {
            let mut active = client.active.try_lock().map_err(|_| busy())?;
            *active = Some(login(scope, endpoint, username, password).await?);
        }
        Action::ClientDisconnect => client.disconnect(scope).await,
    }
    Ok(no_store(()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn endpoint_is_an_https_origin_or_literal_loopback() {
        for value in [
            "https://gateway.test",
            "https://gateway.test:443/",
            "http://127.0.0.1:43210",
            "http://[::1]:43210/",
        ] {
            assert!(endpoint(value).is_some(), "{value}");
        }
        for value in [
            "http://gateway.test",
            "http://192.168.1.9:43210",
            "http://localhost:43210",
            "https://fixture:secret@gateway.test",
            "https://gateway.test:0",
            "https://gateway.test/api",
            "https://gateway.test/?next=elsewhere",
            "https://gateway.test/#fragment",
        ] {
            assert!(endpoint(value).is_none(), "{value}");
        }
    }

    #[tokio::test]
    async fn login_rejects_an_untrusted_tls_peer() {
        use tokio_rustls::{
            TlsAcceptor,
            rustls::{ServerConfig, pki_types::PrivatePkcs8KeyDer},
        };
        let cert = include_bytes!("../observation/policy/tests/fixtures/minimax-fixture-cert.der");
        let key = include_bytes!("../observation/policy/tests/fixtures/minimax-fixture-key.pk8");
        let config = ServerConfig::builder()
            .with_no_client_auth()
            .with_single_cert(
                vec![cert.to_vec().into()],
                PrivatePkcs8KeyDer::from(key.as_slice()).into(),
            )
            .unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin = format!("https://{}", listener.local_addr().unwrap());
        let peer = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            assert!(
                TlsAcceptor::from(std::sync::Arc::new(config))
                    .accept(stream)
                    .await
                    .is_err()
            );
        });
        let Err((_, Json(error))) = login(
            None,
            origin,
            "member".into(),
            "fixture-local-password".into(),
        )
        .await
        else {
            panic!("untrusted TLS login was accepted");
        };
        assert_eq!(error["code"], "iam_client_transport");
        tokio::time::timeout(Duration::from_secs(5), peer)
            .await
            .unwrap()
            .unwrap();
    }
}
