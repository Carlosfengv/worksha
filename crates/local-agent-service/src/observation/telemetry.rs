//! Optional OTLP session telemetry. Each producer has its own credential,
//! listener and bounded writer under the requests plugin's admission scope.
use crate::{ApiResult, AppState, plugin_host::intake::Intake, routes::Routes};
use axum::{
    Json, Router,
    body::to_bytes,
    extract::{Path, Query, Request, State},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use axum_server::tls_rustls::RustlsConfig;
use chrono::Utc;
use local_agent_core::{
    observation::telemetry::{
        ChangeError, EventKind, Grant, Sample, Store, Summary, TelemetryAgent, token_digest,
        valid_session_id,
    },
    plugin::PluginLease,
    providers::{CodexOtelSpec, CodexTelemetryConfig},
    sessions::live::{NativeActivity, NativeTelemetryMetrics},
};
use prost::Message;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeSet, HashMap},
    io::Read,
    net::{Ipv4Addr, SocketAddr, TcpListener},
    path::{Path as FilePath, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::{sync::Semaphore, task::JoinHandle};
use zeroize::Zeroizing;

mod opencode;
#[cfg(test)]
mod tests;
mod tls;
mod wire;

pub(crate) const OWNER: &str = "builtin.requests";
const TOKEN_HEADER: &str = "x-worksha-telemetry-token";
const PROTOBUF: &str = "application/x-protobuf";
const DRAIN: Duration = Duration::from_secs(2);
const RETENTION_INTERVAL: Duration = Duration::from_secs(3600);
const UNAVAILABLE: &str = "遥测接收端暂不可用";

#[derive(Clone)]
pub(crate) struct Scope {
    pub intake: Arc<Intake>,
    pub lease: PluginLease,
}

impl Scope {
    fn admit(&self) -> Result<crate::plugin_host::intake::Permit, ChangeError> {
        let permit = self
            .intake
            .acquire_for(Some(OWNER))
            .ok_or(ChangeError::Unavailable)?;
        self.lease
            .ensure_active()
            .map_err(|_| ChangeError::Changed)?;
        Ok(permit)
    }
}

pub(crate) struct Receivers {
    codex: Arc<Telemetry>,
    claude: Arc<Telemetry>,
    opencode: Arc<opencode::OpenCodeEvents>,
}

impl Receivers {
    pub(crate) fn new(root: &FilePath) -> Self {
        Self {
            codex: Arc::new(Telemetry::new(root, TelemetryAgent::Codex)),
            claude: Arc::new(Telemetry::new(root, TelemetryAgent::Claude)),
            opencode: Arc::new(opencode::OpenCodeEvents::new(root)),
        }
    }

    fn get(&self, agent: TelemetryAgent) -> &Telemetry {
        match agent {
            TelemetryAgent::Codex => &self.codex,
            TelemetryAgent::Claude => &self.claude,
        }
    }

    pub(crate) fn restore(&self, state: &AppState, scope: Scope) {
        self.codex.restore(scope.clone());
        self.claude.restore(scope.clone());
        self.opencode
            .restore(state.sessions.clone(), state.host.clone(), scope);
    }

    pub(crate) fn stop(&self) {
        self.codex.stop();
        self.claude.stop();
        self.opencode.stop();
    }

    pub(crate) fn forget_opencode(&self) {
        self.opencode.forget();
    }

    pub(crate) fn apply_codex_activity(&self, rows: &mut [NativeActivity]) {
        const SESSION_LIMIT: usize = 64;
        const SAMPLE_LIMIT: i64 = 200;
        if !self.codex.is_listening() {
            return;
        }
        let mut sessions = BTreeSet::new();
        for row in rows.iter() {
            if row.agent_id == "codex"
                && let Some(id) = row
                    .session_id
                    .strip_prefix("codex:")
                    .filter(|id| valid_session_id("codex", id))
            {
                sessions.insert(id.to_owned());
                if sessions.len() >= SESSION_LIMIT {
                    break;
                }
            }
        }
        if sessions.is_empty() {
            return;
        }
        let Ok(Some(store)) = Store::existing_readonly(&self.codex.directory) else {
            return;
        };
        let Ok(grant) = store.grant() else {
            return;
        };
        if !grant.enabled() {
            return;
        }
        let now = Utc::now().timestamp_millis();
        let mut samples = HashMap::with_capacity(sessions.len());
        for session in sessions {
            if let Ok(records) = store.samples_bounded(&grant, &session, now, SAMPLE_LIMIT)
                && !records.is_empty()
            {
                samples.insert(session, records);
            }
        }
        if !samples.is_empty() {
            apply_codex_samples(rows, &samples, now);
        }
    }

    pub(crate) async fn drain(&self, budget: Duration) {
        self.opencode.stop();
        tokio::join!(self.codex.drain(budget), self.claude.drain(budget));
    }

    pub(crate) fn start_retention(&self, runtime: crate::runtime::Runtime) {
        let directories = [self.codex.directory.clone(), self.claude.directory.clone()];
        tokio::spawn(async move {
            let mut ticks = tokio::time::interval(RETENTION_INTERVAL);
            ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                tokio::select! {
                    biased;
                    _ = runtime.stopped() => return,
                    _ = ticks.tick() => {}
                }
                let directories = directories.clone();
                let _ = tokio::task::spawn_blocking(move || {
                    let now = Utc::now().timestamp_millis();
                    for directory in directories {
                        if let Ok(Some(mut store)) = Store::existing(&directory) {
                            let _ = store.expire(now);
                        }
                    }
                })
                .await;
            }
        });
    }
}

fn apply_codex_samples(
    rows: &mut [NativeActivity],
    samples_by_session: &HashMap<String, Vec<Sample>>,
    now_ms: i64,
) {
    const MIN_RATE_DURATION_MS: u64 = 100;
    const TERMINAL_GRACE_MS: i64 = 5_000;
    let parse_ms = |value: &str| {
        chrono::DateTime::parse_from_rfc3339(value)
            .ok()
            .map(|at| at.timestamp_millis())
    };
    let mut starts_by_session: HashMap<&str, Vec<i64>> = HashMap::new();
    for row in rows.iter() {
        if row.agent_id == "codex"
            && let Some(session) = row.session_id.strip_prefix("codex:")
            && let Some(started) = row.message_started_at.as_deref().and_then(parse_ms)
        {
            starts_by_session.entry(session).or_default().push(started);
        }
    }
    for starts in starts_by_session.values_mut() {
        starts.sort_unstable();
        starts.dedup();
    }
    let next_start_map: HashMap<(String, i64), i64> = starts_by_session
        .into_iter()
        .flat_map(|(session, starts)| {
            starts
                .windows(2)
                .map(|pair| ((session.to_owned(), pair[0]), pair[1]))
                .collect::<Vec<_>>()
        })
        .collect();
    for row in rows.iter_mut() {
        if row.agent_id != "codex" {
            continue;
        }
        let Some(session) = row.session_id.strip_prefix("codex:") else {
            continue;
        };
        let Some(started) = row.message_started_at.as_deref().and_then(parse_ms) else {
            continue;
        };
        let Some(records) = samples_by_session.get(session) else {
            continue;
        };
        let terminal = matches!(row.phase.as_str(), "waiting_input" | "error" | "cancelled");
        let mut upper = if terminal {
            parse_ms(&row.event_at)
                .unwrap_or(now_ms)
                .saturating_add(TERMINAL_GRACE_MS)
                .min(now_ms.saturating_add(1_000))
        } else {
            now_ms.saturating_add(1_000)
        };
        if let Some(next_started) = next_start_map.get(&(session.to_owned(), started)) {
            upper = upper.min(next_started.saturating_sub(1));
        }
        if upper < started {
            continue;
        }
        let mut matched: Vec<(i64, &Sample)> = records
            .iter()
            .filter(|sample| sample.event.kind == EventKind::StreamCompleted)
            .filter_map(|sample| {
                let at = sample.event.event_ms.unwrap_or(sample.received_ms);
                (at >= started && at <= upper).then_some((at, sample))
            })
            .collect();
        if matched.is_empty() {
            continue;
        }
        matched.sort_by(|(a_at, a), (b_at, b)| {
            a_at.cmp(b_at).then_with(|| a.event.id.cmp(&b.event.id))
        });
        let ttft_ms = matched
            .iter()
            .find_map(|(_, sample)| sample.event.ttft_ms)
            .map(|ms| ms as f64);
        let mut decode_tokens: u64 = 0;
        let mut decode_ms: u64 = 0;
        let mut total_tokens: u64 = 0;
        let mut total_ms: u64 = 0;
        for (_, sample) in &matched {
            let Some(output) = sample.event.output_tokens.filter(|tokens| *tokens > 0) else {
                continue;
            };
            let Some(duration) = sample.event.duration_ms else {
                continue;
            };
            if duration >= MIN_RATE_DURATION_MS {
                total_tokens = total_tokens.saturating_add(u64::from(output));
                total_ms = total_ms.saturating_add(duration);
            }
            if let Some(ttft) = sample.event.ttft_ms
                && let Some(active) = duration.checked_sub(ttft)
                && active >= MIN_RATE_DURATION_MS
            {
                decode_tokens = decode_tokens.saturating_add(u64::from(output));
                decode_ms = decode_ms.saturating_add(active);
            }
        }
        let (tokens_per_second, rate_kind) = if decode_tokens > 0 && decode_ms > 0 {
            let rate = decode_tokens as f64 * 1000.0 / decode_ms as f64;
            (
                rate.is_finite().then_some(rate),
                rate.is_finite().then(|| "decode".to_owned()),
            )
        } else if total_tokens > 0 && total_ms > 0 {
            let rate = total_tokens as f64 * 1000.0 / total_ms as f64;
            (
                rate.is_finite().then_some(rate),
                rate.is_finite().then(|| "throughput".to_owned()),
            )
        } else {
            (None, None)
        };
        if ttft_ms.is_none() && tokens_per_second.is_none() {
            continue;
        }
        row.telemetry = Some(NativeTelemetryMetrics {
            ttft_ms,
            tokens_per_second,
            rate_kind,
            latest_at: matched.last().map(|(at, _)| *at),
            samples: matched.len() as u32,
        });
    }
}

impl Drop for Receivers {
    fn drop(&mut self) {
        self.stop();
    }
}

struct Telemetry {
    directory: PathBuf,
    agent: TelemetryAgent,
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
    #[serde(skip_serializing_if = "Option::is_none")]
    config: Option<CodexTelemetryConfig>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Config {
    revision: i64,
    port: u16,
    ca_path: PathBuf,
}

impl Telemetry {
    fn new(root: &FilePath, agent: TelemetryAgent) -> Self {
        Self {
            directory: agent.directory(root),
            agent,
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
        let Some(store) = Store::existing(&self.directory)? else {
            return Ok(());
        };
        let grant = store.grant()?;
        if !grant.enabled() {
            return Ok(());
        }
        let (tls, _) = tls::config(&self.directory, false)?;
        let socket = bind(grant.port.ok_or(UNAVAILABLE)?)?;
        state.start(self, socket, tls, grant, scope)
    }

    fn is_listening(&self) -> bool {
        self.state.lock().is_ok_and(|state| state.listening())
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
        let (grant, summary) = match Store::existing(&self.directory)? {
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
            config: None,
        })
    }

    fn prepare(&self, revision: i64) -> Result<Config, ChangeError> {
        let _state = self.state.lock().map_err(|_| ChangeError::Unavailable)?;
        let store = Store::prepare(&self.directory).map_err(unavailable)?;
        let grant = store.grant().map_err(unavailable)?;
        if grant.revision != revision || grant.enabled() {
            return Err(ChangeError::Changed);
        }
        let (.., ca_path) = tls::config(&self.directory, true).map_err(unavailable)?;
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
        // The blocking activation can outlive the caller's route admission.
        let _permit = scope.admit()?;
        let mut state = self.state.lock().map_err(unavailable)?;
        let mut store = Store::existing(&self.directory)
            .map_err(unavailable)?
            .ok_or(ChangeError::Changed)?;
        let grant = store.grant().map_err(unavailable)?;
        if grant.revision != revision || grant.enabled() {
            return Err(ChangeError::Changed);
        }
        let (tls, _) = tls::config(&self.directory, false).map_err(unavailable)?;
        let socket = bind(port).map_err(unavailable)?;
        let grant = store.change(revision, Some((port, digest)))?;
        state
            .start(self, socket, tls, grant, scope)
            .map_err(unavailable)
    }

    fn revoke(&self, revision: i64) -> Result<(), ChangeError> {
        let mut state = self.state.lock().map_err(unavailable)?;
        let mut store = Store::existing(&self.directory)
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
        telemetry: &Telemetry,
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
                directory: telemetry.directory.clone(),
                agent: telemetry.agent,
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
    directory: PathBuf,
    agent: TelemetryAgent,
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
    let Ok(permit) = collector.scope.admit() else {
        return protocol_error(StatusCode::SERVICE_UNAVAILABLE, 14, "collector_paused");
    };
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
        let batch = match wire::parse(collector.agent, input) {
            Ok(batch) => batch,
            Err(message) => return protocol_error(StatusCode::BAD_REQUEST, 3, message),
        };
        let result = Store::existing(&collector.directory)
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
                wire::encode_success(collector.agent, rejected),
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
                .permanent("/api/native-telemetry/revoke", post(revoke))
                .permanent("/api/native-telemetry/codex/managed", post(codex_managed)),
        )
        .merge(opencode::routes())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct AgentSelection {
    #[serde(default)]
    agent_id: TelemetryAgent,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Prepare {
    #[serde(default)]
    agent_id: TelemetryAgent,
    expected_revision: i64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Enable {
    #[serde(default)]
    agent_id: TelemetryAgent,
    expected_revision: i64,
    port: u16,
    digest: [u8; 32],
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CodexManaged {
    enabled: bool,
    expected_revision: i64,
    #[serde(default)]
    expected_config_revision: Option<String>,
}

fn attach_codex_config(state: &AppState, agent: TelemetryAgent, status: &mut Status) {
    if matches!(agent, TelemetryAgent::Codex)
        && let Ok(manager) = state.providers.lock()
        && let Ok(config) = manager.codex_telemetry_config()
    {
        status.config = Some(config);
    }
}

async fn status(
    State(state): State<AppState>,
    Query(selection): Query<AgentSelection>,
) -> ApiResult {
    crate::blocking::query(state.query_capacity.clone(), move || {
        let mut status = state
            .observation
            .telemetry
            .get(selection.agent_id)
            .status()
            .map_err(|_| api_failure(ChangeError::Unavailable))?;
        if state.readonly.telemetry_scope().is_err() {
            status.state = "paused";
            status.summary = Summary::default();
        }
        attach_codex_config(&state, selection.agent_id, &mut status);
        crate::json_value(status)
    })
    .await
}

async fn prepare(State(state): State<AppState>, Json(input): Json<Prepare>) -> ApiResult {
    crate::blocking::management(move || {
        let scope = state
            .readonly
            .telemetry_scope()
            .map_err(|_| api_failure(ChangeError::Changed))?;
        let _permit = scope.admit().map_err(api_failure)?;
        crate::json_value(
            state
                .observation
                .telemetry
                .get(input.agent_id)
                .prepare(input.expected_revision)
                .map_err(api_failure)?,
        )
    })
    .await
}

async fn enable(State(state): State<AppState>, Json(input): Json<Enable>) -> ApiResult {
    crate::blocking::management(move || {
        let telemetry = state.observation.telemetry.get(input.agent_id);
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
        let telemetry = state.observation.telemetry.get(input.agent_id);
        telemetry
            .revoke(input.expected_revision)
            .map_err(api_failure)?;
        let mut status = telemetry
            .status()
            .map_err(|_| api_failure(ChangeError::Unavailable))?;
        attach_codex_config(&state, input.agent_id, &mut status);
        crate::json_value(status)
    })
    .await
}

async fn codex_managed(
    State(state): State<AppState>,
    Json(input): Json<CodexManaged>,
) -> ApiResult {
    crate::blocking::management(move || {
        let telemetry = state.observation.telemetry.get(TelemetryAgent::Codex);
        let config_error = crate::providers::error;
        let (config_updated, config_removed) = if input.enabled {
            let scope = state
                .readonly
                .telemetry_scope()
                .map_err(|_| api_failure(ChangeError::Unavailable))?;
            let _permit = scope.admit().map_err(api_failure)?;
            let manager = state
                .providers
                .lock()
                .map_err(|_| api_failure(ChangeError::Unavailable))?;
            let current_config = manager.codex_telemetry_config().map_err(config_error)?;
            if let Some(expected) = input.expected_config_revision.as_deref()
                && current_config.revision != expected
            {
                return Err(config_error(local_agent_core::providers::ConfigError::new(
                    "conflict",
                    "Codex config.toml 已变化，请重新确认后再试",
                )));
            }
            if current_config.state == "custom" {
                return Err(config_error(local_agent_core::providers::ConfigError::new(
                    "conflict",
                    "检测到 ~/.codex/config.toml 中已有自定义 [otel] 配置，为避免覆盖原配置未自动写入；可使用下方的手动导出选项",
                )));
            }
            if current_config.state == "invalid" {
                return Err(config_error(local_agent_core::providers::ConfigError::new(
                    "invalid_config",
                    "Codex config.toml 无法解析，为避免损坏原配置未自动写入",
                )));
            }
            let prepared = telemetry
                .prepare(input.expected_revision)
                .map_err(api_failure)?;
            let ca_path = prepared
                .ca_path
                .to_str()
                .ok_or_else(|| api_failure(ChangeError::Unavailable))?
                .to_owned();
            let token = Zeroizing::new(format!(
                "worksha-otlp-{}{}",
                uuid::Uuid::new_v4().simple(),
                uuid::Uuid::new_v4().simple()
            ));
            let digest = token_digest(&token);
            let spec = CodexOtelSpec {
                port: prepared.port,
                ca_path,
                token: token.to_string(),
            };
            let tx = manager
                .prepare_codex_telemetry(input.expected_config_revision.as_deref(), Some(&spec))
                .map_err(config_error)?
                .ok_or_else(|| api_failure(ChangeError::Unavailable))?;
            if let Err(error) =
                telemetry.enable(prepared.revision, prepared.port, digest, scope)
            {
                let _ = manager.cancel(&tx.id);
                return Err(api_failure(error));
            }
            if let Err(error) = manager.apply_codex_telemetry(&tx.id) {
                let _ = manager.cancel(&tx.id);
                let _ = telemetry.revoke(prepared.revision + 1);
                return Err(config_error(error));
            }
            (true, false)
        } else {
            let current = telemetry
                .status()
                .map_err(|_| api_failure(ChangeError::Unavailable))?;
            if current.enabled {
                telemetry
                    .revoke(input.expected_revision)
                    .map_err(api_failure)?;
            } else if current.revision != input.expected_revision {
                return Err(api_failure(ChangeError::Changed));
            }
            let manager = state
                .providers
                .lock()
                .map_err(|_| api_failure(ChangeError::Unavailable))?;
            let removed = match manager
                .prepare_codex_telemetry(None, None)
                .map_err(config_error)?
            {
                Some(tx) => {
                    manager
                        .apply_codex_telemetry(&tx.id)
                        .map_err(config_error)?;
                    true
                }
                None => false,
            };
            (false, removed)
        };
        let mut status = telemetry
            .status()
            .map_err(|_| api_failure(ChangeError::Unavailable))?;
        if state.readonly.telemetry_scope().is_err() {
            status.state = "paused";
            status.summary = Summary::default();
        }
        attach_codex_config(&state, TelemetryAgent::Codex, &mut status);
        let mut payload = serde_json::to_value(status).map_err(|_| api_failure(ChangeError::Unavailable))?;
        if let Some(object) = payload.as_object_mut() {
            object.insert("configUpdated".into(), serde_json::json!(config_updated));
            object.insert("configRemoved".into(), serde_json::json!(config_removed));
            object.insert("needsRestart".into(), serde_json::json!(config_updated || config_removed));
        }
        Ok(Json(payload))
    })
    .await
}

fn session_grant(state: &AppState, agent: &str) -> Result<u64, Failure> {
    crate::sessions::authorizations(state)?
        .into_iter()
        .find_map(|(id, enabled, revision)| (id == agent && enabled).then_some(revision))
        .filter(|_| state.sessions.source_active(agent))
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
    let (agent, producer, suffix) = match id.split_once(':') {
        Some(("codex", suffix)) => ("codex", Some(TelemetryAgent::Codex), suffix),
        Some(("claude", suffix)) => ("claude", Some(TelemetryAgent::Claude), suffix),
        Some(("opencode", suffix)) => ("opencode", None, suffix),
        _ => return Err(crate::error("遥测会话标识无效".into())),
    };
    if !valid_session_id(agent, suffix) {
        return Err(crate::error("遥测会话标识无效".into()));
    }
    let identifier = suffix.to_owned();
    crate::blocking::query(state.query_capacity.clone(), move || {
        let authorization = session_grant(&state, agent)?;
        if !state
            .sessions
            .contains_session(agent, &id)
            .map_err(crate::native_error)?
        {
            return Err((
                StatusCode::NOT_FOUND,
                Json(serde_json::json!({
                    "code":"not_found","message":"尚未索引此本机会话"
                })),
            ));
        }
        let Some(producer) = producer else {
            let response = state
                .observation
                .telemetry
                .opencode
                .samples(&identifier, authorization)?;
            if session_grant(&state, agent)? != authorization {
                return Err(api_failure(ChangeError::Changed));
            }
            return crate::json_value(response);
        };
        let directory = &state.observation.telemetry.get(producer).directory;
        let Some(store) =
            Store::existing(directory).map_err(|_| api_failure(ChangeError::Unavailable))?
        else {
            return crate::json_value(serde_json::json!({"enabled":false,"samples":[]}));
        };
        let grant = store
            .grant()
            .map_err(|_| api_failure(ChangeError::Unavailable))?;
        let records = store
            .samples(&grant, &identifier, Utc::now().timestamp_millis())
            .map_err(|_| api_failure(ChangeError::Unavailable))?;
        if session_grant(&state, agent)? != authorization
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
