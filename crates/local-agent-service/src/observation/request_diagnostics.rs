//! HTTP evidence and bounded, locally retained payload capture.
mod capture;
mod payload;
mod settings;
mod store;
#[cfg(test)]
mod tests;

use crate::{ApiResult, AppState, error, json_value};
use axum::{
    Json,
    body::{Body, Bytes},
    extract::{Query, State},
    http::{HeaderMap, StatusCode, request::Parts},
    response::Response,
};
use capture::Lease;
use http_body::{Body as HttpBody, Frame, SizeHint};
use payload::{BODY_BYTES, BodyFormat, Http, Redactor, context, path};
use serde::Deserialize;
use serde_json::Value;
use std::{
    path::Path,
    pin::Pin,
    sync::{Arc, Mutex},
    task::{Context, Poll},
};
use store::{
    BodySample, CLIENT_REQUEST, CLIENT_RESPONSE, Store, Target, UPSTREAM_REQUEST, UPSTREAM_RESPONSE,
};
use zeroize::Zeroizing;

pub(super) fn summarize(body: &Value) -> Value {
    context(body)
}

pub(super) struct Diagnostics(Option<Arc<Store>>);

impl Diagnostics {
    pub fn open(directory: &Path) -> Self {
        Self(Store::open(directory).ok().map(Arc::new))
    }

    pub fn begin(
        &self,
        connection: Option<String>,
        parts: &Parts,
        body: &Value,
    ) -> Option<Recording> {
        let store = self.0.clone()?;
        let lease = connection.as_deref().and_then(|key| store.lease(key));
        let mut redactor = Redactor::default();
        redactor.add_headers(&parts.headers);
        if lease.is_some() {
            redactor.add_body_secrets(body);
        }
        let http = Http {
            method: Some(parts.method.to_string()),
            path: path(parts.uri.path()),
            headers: redactor.headers(&parts.headers),
            context: Some(context(body)),
            body_format: Some(BodyFormat::Json),
            ..Http::default()
        };
        let sample = request_body(&redactor, lease.clone(), Some(body));
        Some(Recording(Arc::new(Call {
            store,
            uuid: uuid::Uuid::new_v4().to_string(),
            connection,
            lease,
            redactor: Mutex::new(redactor),
            http,
            sample,
            client_targets: Mutex::default(),
        })))
    }
}

#[derive(Clone)]
pub(super) struct Recording(Arc<Call>);

struct Call {
    store: Arc<Store>,
    uuid: String,
    connection: Option<String>,
    lease: Option<Arc<Lease>>,
    redactor: Mutex<Redactor>,
    http: Http,
    sample: BodySample,
    client_targets: Mutex<Vec<Target>>,
}

impl Recording {
    fn lease(&self) -> Option<Arc<Lease>> {
        self.0
            .lease
            .as_ref()
            .filter(|lease| lease.active())
            .cloned()
    }

    pub fn track(&self, request_id: &str) {
        let Ok(mut targets) = self.0.client_targets.lock() else {
            return;
        };
        if targets.iter().any(|target| target.request_id == request_id) {
            return;
        }
        let client_id = self.client_id(request_id);
        let target = Target {
            id: client_id.clone(),
            request_id: request_id.into(),
            client_id,
            connection: self.0.connection.clone(),
            side: CLIENT_REQUEST,
        };
        self.0
            .store
            .record(target.clone(), self.0.http.clone(), self.0.sample.clone());
        targets.push(target);
    }

    fn client_id(&self, request_id: &str) -> String {
        format!("{}:{request_id}", self.0.uuid)
    }

    fn target(&self, request_id: &str, id: &str, side: i64) -> Target {
        Target {
            id: id.into(),
            request_id: request_id.into(),
            client_id: self.client_id(request_id),
            connection: self.0.connection.clone(),
            side,
        }
    }

    pub fn sent(
        &self,
        request_id: &str,
        attempt_id: &str,
        call: &reqwest::Request,
        summary: Option<Value>,
    ) {
        self.track(request_id);
        let Ok(mut redactor) = self.0.redactor.lock() else {
            return;
        };
        redactor.add_headers(call.headers());
        let lease = self.lease();
        let body = lease.as_ref().and_then(|_| {
            let bytes = call.body()?.as_bytes()?;
            if bytes.len() > 512 * 1024 {
                return None;
            }
            serde_json::from_slice::<Value>(bytes).ok()
        });
        if let Some(body) = &body {
            redactor.add_body_secrets(body);
        }
        let http = Http {
            method: Some(call.method().to_string()),
            path: path(call.url().path()),
            headers: redactor.headers(call.headers()),
            context: body.as_ref().map(context).or(summary),
            body_format: Some(BodyFormat::Json),
            ..Http::default()
        };
        let sample = request_body(&redactor, lease, body.as_ref());
        self.0.store.record(
            self.target(request_id, attempt_id, UPSTREAM_REQUEST),
            http,
            sample,
        );
    }

    pub fn upstream(
        &self,
        request_id: &str,
        attempt_id: &str,
        status: StatusCode,
        headers: &HeaderMap,
        adapted: bool,
    ) -> Option<ResponseSample> {
        self.response(
            vec![self.target(request_id, attempt_id, UPSTREAM_RESPONSE)],
            status,
            headers,
            adapted,
        )
    }

    pub fn downstream(&self, response: Response) -> Response {
        let targets = self
            .0
            .client_targets
            .lock()
            .ok()
            .map(|targets| {
                targets
                    .iter()
                    .cloned()
                    .map(|target| Target {
                        side: CLIENT_RESPONSE,
                        ..target
                    })
                    .collect()
            })
            .unwrap_or_default();
        let sample = self.response(targets, response.status(), response.headers(), false);
        if let Some(sample) = sample {
            let (parts, body) = response.into_parts();
            if body.is_end_stream() {
                sample.finish(true);
                return Response::from_parts(parts, body);
            }
            return Response::from_parts(
                parts,
                Body::new(SampledBody {
                    body,
                    sample: Some(sample),
                }),
            );
        }
        response
    }

    fn response(
        &self,
        targets: Vec<Target>,
        status: StatusCode,
        headers: &HeaderMap,
        adapted: bool,
    ) -> Option<ResponseSample> {
        if targets.is_empty() {
            return None;
        }
        let mut redactor = self.0.redactor.lock().ok()?;
        redactor.add_headers(headers);
        let lease = self.lease();
        let sse = super::stream::is_event_stream(headers);
        let json = headers
            .get("content-type")
            .and_then(|header| header.to_str().ok())
            .and_then(|value| value.split(';').next())
            .is_some_and(|value| {
                value.trim().eq_ignore_ascii_case("application/json")
                    || value.trim().ends_with("+json")
            });
        let readable = !adapted
            && (sse || json)
            && headers
                .get("content-encoding")
                .is_none_or(|encoding| encoding == "identity");
        let state = if lease.is_none() {
            "disabled"
        } else if readable {
            "pending"
        } else {
            "unavailable"
        };
        let http = Http {
            status: Some(status.as_u16()),
            headers: redactor.headers(headers),
            body_format: readable.then_some(if sse {
                BodyFormat::Sse
            } else {
                BodyFormat::Json
            }),
            ..Http::default()
        };
        for target in &targets {
            self.0.store.record(
                target.clone(),
                http.clone(),
                BodySample::new(state, None, lease.clone()),
            );
        }
        Some(ResponseSample {
            recording: self.clone(),
            lease: lease.filter(|_| readable)?,
            targets,
            bytes: Zeroizing::new(Vec::new()),
            sse,
            truncated: false,
        })
    }
}

fn request_body(
    redactor: &Redactor,
    lease: Option<Arc<Lease>>,
    body: Option<&Value>,
) -> BodySample {
    if lease.is_none() {
        return BodySample::new("disabled", None, None);
    }
    let (json, truncated) = body.map_or((None, true), |body| redactor.json(body));
    BodySample::new(if truncated { "truncated" } else { "ready" }, json, lease)
}

pub(super) struct ResponseSample {
    recording: Recording,
    lease: Arc<Lease>,
    targets: Vec<Target>,
    bytes: Zeroizing<Vec<u8>>,
    sse: bool,
    truncated: bool,
}

impl ResponseSample {
    pub fn feed(&mut self, bytes: &[u8]) {
        if !self.lease.active() || self.truncated {
            return;
        }
        let remaining = BODY_BYTES.saturating_sub(self.bytes.len());
        self.bytes
            .extend_from_slice(&bytes[..remaining.min(bytes.len())]);
        self.truncated = bytes.len() > remaining;
    }

    pub fn finish(mut self, complete: bool) {
        self.save(complete);
    }

    fn save(&mut self, complete: bool) {
        let targets = std::mem::take(&mut self.targets);
        if targets.is_empty() {
            return;
        }
        let (json, clipped) = if self.lease.active() {
            self.recording
                .0
                .redactor
                .lock()
                .ok()
                .map(|mut redactor| {
                    redactor.response(&self.bytes, self.sse, self.truncated || !complete)
                })
                .unwrap_or_default()
        } else {
            (None, false)
        };
        let state = if !self.lease.active() {
            "disabled"
        } else if self.truncated || clipped {
            "truncated"
        } else if !complete {
            "partial"
        } else if json.is_some() {
            "ready"
        } else {
            "unavailable"
        };
        for target in targets {
            self.recording.0.store.finish(
                target,
                BodySample::new(state, json.clone(), Some(self.lease.clone())),
            );
        }
    }
}

impl Drop for ResponseSample {
    fn drop(&mut self) {
        self.save(false);
    }
}

struct SampledBody {
    body: Body,
    sample: Option<ResponseSample>,
}

impl HttpBody for SampledBody {
    type Data = Bytes;
    type Error = axum::Error;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, Self::Error>>> {
        let frame = std::task::ready!(Pin::new(&mut self.body).poll_frame(cx));
        match &frame {
            Some(Ok(frame)) => {
                if let Some(sample) = &mut self.sample
                    && let Some(bytes) = frame.data_ref()
                {
                    sample.feed(bytes);
                }
                if self.body.is_end_stream()
                    && let Some(sample) = self.sample.take()
                {
                    sample.finish(true);
                }
            }
            None => {
                if let Some(sample) = self.sample.take() {
                    sample.finish(true);
                }
            }
            Some(Err(_)) => {
                self.sample.take();
            }
        }
        Poll::Ready(frame)
    }

    fn is_end_stream(&self) -> bool {
        self.body.is_end_stream()
    }
    fn size_hint(&self) -> SizeHint {
        self.body.size_hint()
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ReadDiagnostics {
    id: String,
    attempt_id: Option<String>,
    #[serde(default)]
    include_body: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SetCapture {
    id: String,
    attempt_id: Option<String>,
    enabled: bool,
}

fn validate(id: &str, attempt: Option<&str>) -> Result<(), String> {
    if std::iter::once(id)
        .chain(attempt)
        .any(|id| id.is_empty() || id.len() > 1024)
    {
        return Err("请求或尝试 ID 无效".into());
    }
    Ok(())
}

fn records(state: &AppState, id: &str) -> Result<Arc<Store>, String> {
    state.observation.hub.query(|history| {
        if history
            .request_detail(id)?
            .is_some_and(|row| row["source"] == "gateway" && row["id"] == id)
        {
            Ok(())
        } else {
            Err("该请求的网关记录已不可用".into())
        }
    })?;
    diagnostic_store(state)
}

fn diagnostic_store(state: &AppState) -> Result<Arc<Store>, String> {
    state
        .observation
        .diagnostics
        .0
        .clone()
        .ok_or_else(store::unavailable)
}

pub async fn detail(
    State(state): State<AppState>,
    Query(query): Query<ReadDiagnostics>,
) -> ApiResult {
    validate(&query.id, query.attempt_id.as_deref()).map_err(error)?;
    crate::blocking::query(state.query_capacity.clone(), move || {
        let store = records(&state, &query.id).map_err(error)?;
        json_value(
            store
                .detail(&query.id, query.attempt_id.as_deref(), query.include_body)
                .map_err(error)?,
        )
    })
    .await
}

pub async fn set_capture(
    State(state): State<AppState>,
    Json(input): Json<SetCapture>,
) -> ApiResult {
    validate(&input.id, input.attempt_id.as_deref()).map_err(error)?;
    crate::blocking::query(state.query_capacity.clone(), move || {
        let store = records(&state, &input.id).map_err(error)?;
        json_value(
            store
                .set_capture(&input.id, input.attempt_id.as_deref(), input.enabled)
                .map_err(error)?,
        )
    })
    .await
}

pub(crate) async fn capture_settings(State(state): State<AppState>) -> ApiResult {
    let store = diagnostic_store(&state).map_err(error)?;
    crate::blocking::query(state.query_capacity.clone(), move || {
        json_value(store.settings().map_err(error)?)
    })
    .await
}

pub(crate) async fn save_capture_settings(
    State(state): State<AppState>,
    Json(update): Json<settings::Update>,
) -> ApiResult {
    let store = diagnostic_store(&state).map_err(error)?;
    crate::blocking::query(state.query_capacity.clone(), move || {
        json_value(store.save_settings(update).map_err(error)?)
    })
    .await
}
