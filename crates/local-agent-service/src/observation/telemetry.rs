//! Optional Codex session telemetry. The listener shares the requests plugin's
//! admission scope and uses an independent, bounded SQLite writer.
use crate::{ApiResult, AppState, plugin_host::intake::Intake, routes::Routes};
use axum::{
    Json, Router,
    body::to_bytes,
    extract::{Path, Request, State},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use axum_server::tls_rustls::RustlsConfig;
use chrono::Utc;
use local_agent_core::{
    observation::telemetry::{ChangeError, Grant, Store, Summary},
    plugin::PluginLease,
};
use prost::Message;
use serde::{Deserialize, Serialize};
use std::{
    io::Read,
    net::{Ipv4Addr, SocketAddr, TcpListener},
    path::{Path as FilePath, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::{sync::Semaphore, task::JoinHandle};

#[cfg(test)]
mod tests;
mod tls;
mod wire;

pub(crate) const OWNER: &str = "builtin.requests";
const TOKEN_HEADER: &str = "x-worksha-telemetry-token";
const PROTOBUF: &str = "application/x-protobuf";
const DRAIN: Duration = Duration::from_secs(2);
const UNAVAILABLE: &str = "遥测接收端暂不可用";

#[derive(Clone)]
pub(crate) struct Scope {
    pub intake: Arc<Intake>,
    pub lease: PluginLease,
}

pub(crate) struct Telemetry {
    root: PathBuf,
    state: Mutex<Listeners>,
}

#[derive(Default)]
struct Listeners {
    active: Option<Listener>,
    retiring: Vec<JoinHandle<()>>,
}

struct Listener {
    handle: axum_server::Handle<SocketAddr>,
    task: JoinHandle<()>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Status {
    revision: i64,
    enabled: bool,
    endpoint: Option<String>,
    state: &'static str,
    #[serde(flatten)]
    summary: Summary,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Config {
    revision: i64,
    port: u16,
    ca_path: PathBuf,
}

impl Telemetry {
    pub(crate) fn new(root: &FilePath) -> Self {
        Self {
            root: root.to_owned(),
            state: Mutex::new(Listeners::default()),
        }
    }

    pub(crate) fn restore(self: &Arc<Self>, scope: Scope) {
        if self.try_restore(scope.clone()).is_ok() {
            return;
        }
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            return;
        };
        // A composition switch can restore the same endpoint while its old
        // listener is still closing. Retry only under this activation lease.
        let telemetry = Arc::downgrade(self);
        runtime.spawn(async move {
            for delay in [100, 400, 1500] {
                tokio::time::sleep(Duration::from_millis(delay)).await;
                let Some(telemetry) = telemetry.upgrade() else {
                    break;
                };
                let scope = scope.clone();
                if tokio::task::spawn_blocking(move || telemetry.try_restore(scope))
                    .await
                    .is_ok_and(|result| result.is_ok())
                {
                    break;
                }
            }
        });
    }

    fn try_restore(&self, scope: Scope) -> Result<(), &'static str> {
        let mut state = self.state.lock().map_err(|_| UNAVAILABLE)?;
        if scope.lease.ensure_active().is_err() || state.listening() {
            return Ok(());
        }
        let Some(store) = Store::existing(&self.root)? else {
            return Ok(());
        };
        let grant = store.grant()?;
        if !grant.enabled() {
            return Ok(());
        }
        let (tls, _) = tls::config(&self.root, false)?;
        let socket = bind(grant.port.ok_or(UNAVAILABLE)?)?;
        state.start(&self.root, socket, tls, grant, scope)
    }

    pub(crate) fn stop(&self) {
        if let Ok(mut state) = self.state.lock() {
            state.stop();
        }
    }

    pub(crate) async fn drain(&self, budget: Duration) {
        let retiring = {
            let Ok(mut state) = self.state.lock() else {
                return;
            };
            state.stop();
            std::mem::take(&mut state.retiring)
        };
        let deadline = Instant::now() + budget;
        for mut task in retiring {
            if tokio::time::timeout(
                deadline.saturating_duration_since(Instant::now()),
                &mut task,
            )
            .await
            .is_err()
            {
                task.abort();
            }
        }
    }

    fn status(&self) -> Result<Status, &'static str> {
        let state = self.state.lock().map_err(|_| UNAVAILABLE)?;
        let now = Utc::now().timestamp_millis();
        let (grant, summary) = match Store::existing(&self.root)? {
            Some(store) => {
                let grant = store.grant()?;
                let summary = store.summary(&grant, now)?;
                (grant, summary)
            }
            None => Default::default(),
        };
        let enabled = grant.enabled();
        let reported = match (enabled, state.listening(), summary.last_received_ms) {
            (false, _, _) => "disabled",
            (true, false, _) => "unavailable",
            (true, true, None) => "waiting",
            (true, true, Some(at)) if (0..60_000).contains(&now.saturating_sub(at)) => "receiving",
            (true, true, Some(_)) => "idle",
        };
        Ok(Status {
            revision: grant.revision,
            enabled,
            endpoint: grant.port.filter(|_| enabled).map(endpoint),
            state: reported,
            summary,
        })
    }

    fn prepare(&self, revision: i64) -> Result<Config, ChangeError> {
        let _state = self.state.lock().map_err(|_| ChangeError::Unavailable)?;
        let store = Store::prepare(&self.root).map_err(unavailable)?;
        let grant = store.grant().map_err(unavailable)?;
        if grant.revision != revision || grant.enabled() {
            return Err(ChangeError::Changed);
        }
        let (.., ca_path) = tls::config(&self.root, true).map_err(unavailable)?;
        let socket = bind(grant.port.unwrap_or(0))
            .or_else(|_| bind(0))
            .map_err(unavailable)?;
        let port = socket.local_addr().map_err(unavailable)?.port();
        Ok(Config {
            revision,
            port,
            ca_path,
        })
    }

    fn enable(
        &self,
        revision: i64,
        port: u16,
        digest: [u8; 32],
        scope: Scope,
    ) -> Result<(), ChangeError> {
        if port == 0 {
            return Err(ChangeError::Changed);
        }
        let mut state = self.state.lock().map_err(unavailable)?;
        let mut store = Store::existing(&self.root)
            .map_err(unavailable)?
            .ok_or(ChangeError::Changed)?;
        let grant = store.grant().map_err(unavailable)?;
        if grant.revision != revision || grant.enabled() {
            return Err(ChangeError::Changed);
        }
        let (tls, _) = tls::config(&self.root, false).map_err(unavailable)?;
        let socket = bind(port).map_err(unavailable)?;
        let grant = store.change(revision, Some((port, digest)))?;
        state
            .start(&self.root, socket, tls, grant, scope)
            .map_err(unavailable)
    }

    fn revoke(&self, revision: i64) -> Result<(), ChangeError> {
        let mut state = self.state.lock().map_err(unavailable)?;
        let mut store = Store::existing(&self.root)
            .map_err(unavailable)?
            .ok_or(ChangeError::Changed)?;
        store.change(revision, None)?;
        state.stop();
        Ok(())
    }
}

impl Listeners {
    fn listening(&self) -> bool {
        self.active
            .as_ref()
            .is_some_and(|worker| !worker.task.is_finished())
    }

    fn stop(&mut self) {
        self.retiring.retain(|task| !task.is_finished());
        if let Some(listener) = self.active.take() {
            listener.handle.graceful_shutdown(Some(DRAIN));
            self.retiring.push(listener.task);
        }
    }

    fn start(
        &mut self,
        root: &FilePath,
        socket: TcpListener,
        tls: RustlsConfig,
        grant: Grant,
        scope: Scope,
    ) -> Result<(), &'static str> {
        let port = socket.local_addr().map_err(|_| UNAVAILABLE)?.port();
        let runtime = tokio::runtime::Handle::try_current().map_err(|_| UNAVAILABLE)?;
        let server = axum_server::from_tcp_rustls(socket, tls).map_err(|_| UNAVAILABLE)?;
        let app = Router::new()
            .route("/v1/logs", post(ingest))
            .with_state(Collector {
                root: root.to_owned(),
                host: format!("127.0.0.1:{port}"),
                grant,
                scope,
                capacity: Arc::new(Semaphore::new(4)),
            });
        let handle = axum_server::Handle::new();
        let server = server.handle(handle.clone());
        self.stop();
        let task = runtime.spawn(async move {
            let _ = server.serve(app.into_make_service()).await;
        });
        self.active = Some(Listener { handle, task });
        Ok(())
    }
}

impl Drop for Listeners {
    fn drop(&mut self) {
        self.stop();
    }
}

fn bind(port: u16) -> Result<TcpListener, &'static str> {
    let socket =
        TcpListener::bind((Ipv4Addr::LOCALHOST, port)).map_err(|_| "遥测回环端口不可用")?;
    socket.set_nonblocking(true).map_err(|_| UNAVAILABLE)?;
    Ok(socket)
}

fn endpoint(port: u16) -> String {
    format!("https://127.0.0.1:{port}/v1/logs")
}

#[derive(Clone)]
struct Collector {
    root: PathBuf,
    host: String,
    grant: Grant,
    scope: Scope,
    capacity: Arc<Semaphore>,
}

async fn ingest(State(collector): State<Collector>, request: Request) -> Response {
    let headers = request.headers();
    if header_text(headers, header::HOST.as_str()) != Some(collector.host.as_str())
        || headers.contains_key(header::ORIGIN)
        || !header_text(headers, TOKEN_HEADER).is_some_and(|token| collector.grant.accepts(token))
    {
        return protocol_error(StatusCode::UNAUTHORIZED, 16, "unauthenticated");
    }
    if header_text(headers, header::CONTENT_TYPE.as_str())
        .and_then(|value| value.split(';').next())
        .map(str::trim)
        != Some(PROTOBUF)
    {
        return protocol_error(StatusCode::UNSUPPORTED_MEDIA_TYPE, 3, "protobuf_required");
    }
    let gzip = match header_text(headers, header::CONTENT_ENCODING.as_str()) {
        None if !headers.contains_key(header::CONTENT_ENCODING) => false,
        Some("identity") => false,
        Some("gzip") => true,
        _ => {
            return protocol_error(
                StatusCode::UNSUPPORTED_MEDIA_TYPE,
                3,
                "encoding_unsupported",
            );
        }
    };
    let Some(permit) = collector.scope.intake.acquire_for(Some(OWNER)) else {
        return protocol_error(StatusCode::SERVICE_UNAVAILABLE, 14, "collector_paused");
    };
    if collector.scope.lease.ensure_active().is_err() {
        return protocol_error(StatusCode::SERVICE_UNAVAILABLE, 14, "collector_paused");
    }
    let Ok(capacity) = collector.capacity.try_acquire_owned() else {
        return protocol_error(StatusCode::TOO_MANY_REQUESTS, 8, "collector_busy");
    };
    let body = match tokio::time::timeout(
        Duration::from_secs(2),
        to_bytes(request.into_body(), wire::BODY_LIMIT),
    )
    .await
    {
        Ok(Ok(body)) => body,
        Ok(Err(_)) => return protocol_error(StatusCode::PAYLOAD_TOO_LARGE, 8, "body_limit"),
        Err(_) => return protocol_error(StatusCode::SERVICE_UNAVAILABLE, 14, "body_timeout"),
    };
    // The blocking decoder/transaction owns both permits even if the exporter
    // disconnects before the reply. Plugin transitions drain the actual writer.
    let outcome = tokio::task::spawn_blocking(move || {
        let (_permit, _capacity) = (permit, capacity);
        let decompressed;
        let input = if gzip {
            let decoder = flate2::read::MultiGzDecoder::new(body.as_ref());
            let mut bytes = Vec::new();
            if decoder
                .take(wire::BODY_LIMIT as u64 + 1)
                .read_to_end(&mut bytes)
                .is_err()
            {
                return protocol_error(StatusCode::BAD_REQUEST, 3, "invalid_gzip");
            }
            if bytes.len() > wire::BODY_LIMIT {
                return protocol_error(StatusCode::PAYLOAD_TOO_LARGE, 8, "decoded_body_limit");
            }
            decompressed = bytes;
            &decompressed
        } else {
            body.as_ref()
        };
        let batch = match wire::parse(input) {
            Ok(batch) => batch,
            Err(message) => return protocol_error(StatusCode::BAD_REQUEST, 3, message),
        };
        let result = Store::existing(&collector.root)
            .map_err(unavailable)
            .and_then(|store| store.ok_or(ChangeError::Changed))
            .and_then(|mut store| {
                store.ingest(
                    &collector.grant,
                    &batch.digest,
                    &batch.events,
                    batch.rejected,
                    Utc::now().timestamp_millis(),
                )
            });
        match result {
            Ok(rejected) => (
                [(header::CONTENT_TYPE, PROTOBUF)],
                wire::encode_success(rejected),
            )
                .into_response(),
            Err(ChangeError::Changed) => {
                protocol_error(StatusCode::UNAUTHORIZED, 16, "grant_changed")
            }
            Err(ChangeError::Unavailable) => {
                protocol_error(StatusCode::SERVICE_UNAVAILABLE, 14, "store_unavailable")
            }
        }
    })
    .await;
    outcome.unwrap_or_else(|_| {
        protocol_error(StatusCode::SERVICE_UNAVAILABLE, 14, "collector_interrupted")
    })
}

fn header_text<'a>(headers: &'a HeaderMap, key: &str) -> Option<&'a str> {
    let mut values = headers.get_all(key).iter();
    let value = values.next()?.to_str().ok()?;
    values.next().is_none().then_some(value)
}

fn protocol_error(status: StatusCode, code: i32, message: &str) -> Response {
    let error = wire::ProtocolError {
        code,
        message: message.into(),
    };
    (
        status,
        [(header::CONTENT_TYPE, PROTOBUF)],
        error.encode_to_vec(),
    )
        .into_response()
}

fn unavailable(_: impl Sized) -> ChangeError {
    ChangeError::Unavailable
}

type Failure = (StatusCode, Json<serde_json::Value>);

fn api_failure(error: ChangeError) -> Failure {
    let (status, code, message) = match error {
        ChangeError::Changed => (
            StatusCode::CONFLICT,
            "stale_snapshot",
            "遥测授权或接收端口已变化，请重新核对",
        ),
        ChangeError::Unavailable => (StatusCode::SERVICE_UNAVAILABLE, "unavailable", UNAVAILABLE),
    };
    (
        status,
        Json(serde_json::json!({"code":code,"message":message})),
    )
}

pub(crate) fn routes() -> Routes {
    Routes::owned(OWNER, &["/api/native-telemetry"])
        .route("/api/native-telemetry", axum::routing::put(enable))
        .route("/api/native-telemetry/prepare", post(prepare))
        .route("/api/native-telemetry/sessions/{id}", get(samples))
        .merge(
            Routes::global()
                .permanent("/api/native-telemetry/status", get(status))
                .permanent("/api/native-telemetry/revoke", post(revoke)),
        )
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Prepare {
    expected_revision: i64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Enable {
    expected_revision: i64,
    port: u16,
    digest: [u8; 32],
}

async fn status(State(state): State<AppState>) -> ApiResult {
    crate::blocking::query(state.query_capacity.clone(), move || {
        let mut status = state
            .observation
            .telemetry
            .status()
            .map_err(|_| api_failure(ChangeError::Unavailable))?;
        if state.readonly.telemetry_scope().is_err() {
            status.state = "paused";
            status.summary = Summary::default();
        }
        crate::json_value(status)
    })
    .await
}

async fn prepare(State(state): State<AppState>, Json(input): Json<Prepare>) -> ApiResult {
    crate::blocking::management(move || {
        crate::json_value(
            state
                .observation
                .telemetry
                .prepare(input.expected_revision)
                .map_err(api_failure)?,
        )
    })
    .await
}

async fn enable(State(state): State<AppState>, Json(input): Json<Enable>) -> ApiResult {
    crate::blocking::management(move || {
        let telemetry = &state.observation.telemetry;
        let scope = state
            .readonly
            .telemetry_scope()
            .map_err(|_| api_failure(ChangeError::Changed))?;
        telemetry
            .enable(input.expected_revision, input.port, input.digest, scope)
            .map_err(api_failure)?;
        crate::json_value(
            telemetry
                .status()
                .map_err(|_| api_failure(ChangeError::Unavailable))?,
        )
    })
    .await
}

async fn revoke(State(state): State<AppState>, Json(input): Json<Prepare>) -> ApiResult {
    crate::blocking::management(move || {
        let telemetry = &state.observation.telemetry;
        telemetry
            .revoke(input.expected_revision)
            .map_err(api_failure)?;
        crate::json_value(
            telemetry
                .status()
                .map_err(|_| api_failure(ChangeError::Unavailable))?,
        )
    })
    .await
}

fn session_grant(state: &AppState) -> Result<u64, Failure> {
    crate::sessions::authorizations(state)?
        .into_iter()
        .find_map(|(id, enabled, revision)| (id == "codex" && enabled).then_some(revision))
        .filter(|_| state.sessions.source_active("codex"))
        .ok_or_else(|| {
            (
                StatusCode::FORBIDDEN,
                Json(serde_json::json!({
                    "code":"unauthorized","message":"此会话的本机来源读取权限已关闭"
                })),
            )
        })
}

async fn samples(State(state): State<AppState>, Path(id): Path<String>) -> ApiResult {
    let identifier = id
        .strip_prefix("codex:")
        .and_then(|id| uuid::Uuid::parse_str(id).ok())
        .filter(|uuid| format!("codex:{uuid}") == id)
        .ok_or_else(|| crate::error("Codex 会话标识无效".into()))?;
    crate::blocking::query(state.query_capacity.clone(), move || {
        let authorization = session_grant(&state)?;
        if !state
            .sessions
            .contains_codex_session(&id)
            .map_err(crate::native_error)?
        {
            return Err((
                StatusCode::NOT_FOUND,
                Json(serde_json::json!({
                    "code":"not_found","message":"尚未索引此 Codex 会话"
                })),
            ));
        }
        let root = &state.observation.telemetry.root;
        let Some(store) =
            Store::existing(root).map_err(|_| api_failure(ChangeError::Unavailable))?
        else {
            return crate::json_value(serde_json::json!({"enabled":false,"samples":[]}));
        };
        let grant = store
            .grant()
            .map_err(|_| api_failure(ChangeError::Unavailable))?;
        let records = store
            .samples(
                &grant,
                &identifier.to_string(),
                Utc::now().timestamp_millis(),
            )
            .map_err(|_| api_failure(ChangeError::Unavailable))?;
        if session_grant(&state)? != authorization
            || store
                .grant()
                .map_err(|_| api_failure(ChangeError::Unavailable))?
                .revision
                != grant.revision
        {
            return Err(api_failure(ChangeError::Changed));
        }
        crate::json_value(serde_json::json!({"enabled":grant.enabled(),"samples":records}))
    })
    .await
}
