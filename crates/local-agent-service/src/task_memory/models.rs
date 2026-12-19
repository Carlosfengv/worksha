//! Only committed plugin activations and explicit retries may start downloads.
//! Status reads and inference never initiate network traffic.
use super::{ApiResult, AppState, PLUGIN, blocking, changed, json_value, scope, unavailable};
use axum::{Json, extract::State};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{path::PathBuf, sync::Mutex};
use tokio::sync::Notify;

#[cfg(target_os = "macos")]
mod native;
#[cfg(target_os = "macos")]
pub(super) use native::Native;
#[cfg(target_os = "macos")]
use {
    super::{assets, bge, e5},
    std::{
        path::Path,
        sync::atomic::{AtomicU8, Ordering},
        time::Duration,
    },
};

#[cfg(target_os = "macos")]
const ENCODER: u8 = 1;
#[cfg(target_os = "macos")]
const RANKER: u8 = 2;

#[derive(Clone, Copy, Default, Serialize)]
#[serde(tag = "phase", rename_all = "camelCase")]
pub(super) enum Status {
    #[default]
    Checking,
    Downloading {
        model: &'static str,
        bytes: u64,
        total: u64,
    },
    Loading {
        model: &'static str,
    },
    Standby,
    Ready {
        reranking: bool,
        deferred: bool,
    },
    Failed {
        model: &'static str,
        message: &'static str,
    },
    Unsupported,
}

#[derive(Default)]
pub(crate) struct Models {
    wake: Notify,
    #[cfg(target_os = "macos")]
    requested: AtomicU8,
    #[cfg(target_os = "macos")]
    demand: Notify,
    status: Mutex<Status>,
}

impl Models {
    pub(crate) fn activation_changed(&self) {
        self.update(Status::Checking);
        self.wake.notify_one();
    }

    pub(super) fn update(&self, next: Status) {
        *self.status.lock().unwrap_or_else(|e| e.into_inner()) = next;
    }

    // Never wait on the model worker from an interactive request. One
    // notification can cover many concurrent searches and rerank attempts.
    pub(super) fn request(&self, rerank: bool) {
        #[cfg(target_os = "macos")]
        {
            let mut bits = 0;
            if !e5::ready() {
                bits |= ENCODER;
            }
            if rerank && !bge::MODEL.ready() {
                bits |= RANKER;
            }
            if bits != 0 && self.requested.fetch_or(bits, Ordering::Release) & bits != bits {
                self.demand.notify_one();
            }
        }
        #[cfg(not(target_os = "macos"))]
        let _ = rerank;
    }

    #[cfg(target_os = "macos")]
    async fn release(disabled: bool) {
        // Wait for any native call to finish off the async executor. Check
        // idle time under the inference guard, not against a stale sample.
        let _ = tokio::task::spawn_blocking(move || {
            let timeout = |minutes: u64| {
                if disabled {
                    Duration::ZERO
                } else {
                    Duration::from_secs(60 * minutes)
                }
            };
            bge::MODEL.release_after(timeout(5));
            e5::MODEL.release_after(timeout(15));
        })
        .await;
    }

    #[cfg(target_os = "macos")]
    async fn serve(&self, state: &AppState, root: &Path) {
        let supported = assets::supported();
        if supported == 0 {
            self.update(Status::Unsupported);
            self.wake.notified().await;
            return;
        }
        let mut failure = None;
        for model in ["E5", "BGE"].into_iter().take(supported as usize) {
            tokio::select! {
                biased;
                _ = self.wake.notified() => return,
                installed = assets::prepare(root, model, self, false) => {
                    if let Err(message) = installed {
                        failure = Some(Status::Failed { model, message });
                        break;
                    }
                }
            }
        }
        let mut sweep = tokio::time::interval(Duration::from_secs(30));
        sweep.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            let status = if e5::ready() {
                let reranking = bge::MODEL.ready();
                Status::Ready {
                    reranking,
                    deferred: supported >= 2 && !reranking,
                }
            } else {
                Status::Standby
            };
            self.update(failure.unwrap_or(status));
            let bits = tokio::select! {
                biased;
                _ = self.wake.notified() => return,
                _ = sweep.tick() => {
                    if e5::ready() || bge::MODEL.ready() {
                        Self::release(false).await;
                    }
                    continue;
                },
                _ = self.demand.notified() => self.requested.swap(0, Ordering::Acquire),
            };
            if matches!(failure, Some(Status::Failed { model: "E5", .. })) {
                continue;
            }
            // Keep the native loads sequential. Don't cancel a blocking
            // Core ML open halfway through plugin deactivation.
            if !e5::ready() && bits != 0 {
                self.update(Status::Loading { model: "E5" });
                if let Err(message) = assets::prepare(root, "E5", self, true).await {
                    failure = Some(Status::Failed {
                        model: "E5",
                        message,
                    });
                    continue;
                }
                state.readonly.memory_automation.refresh();
            }
            if bits & RANKER != 0
                && supported >= 2
                && failure.is_none()
                && !bge::MODEL.ready()
                && crate::plugin_host::features::active(state, PLUGIN)
            {
                self.update(Status::Loading { model: "BGE" });
                if let Err(message) = assets::prepare(root, "BGE", self, true).await {
                    failure = Some(Status::Failed {
                        model: "BGE",
                        message,
                    });
                }
            }
        }
    }

    pub(crate) async fn run(state: AppState, lifecycle: crate::runtime::Runtime, root: PathBuf) {
        let worker = &state.readonly.memory_models;
        let prepare = async {
            loop {
                worker.update(Status::Checking);
                if crate::plugin_host::features::active(&state, PLUGIN) {
                    #[cfg(target_os = "macos")]
                    {
                        worker.serve(&state, &root).await;
                        continue;
                    }
                    #[cfg(not(target_os = "macos"))]
                    {
                        let _ = &root;
                        worker.update(Status::Unsupported);
                    }
                }
                #[cfg(target_os = "macos")]
                {
                    worker.requested.store(0, Ordering::Release);
                    Self::release(true).await;
                }
                worker.wake.notified().await;
            }
        };
        tokio::select! {
            _ = lifecycle.stopped() => {},
            _ = prepare => {},
        }
    }
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "camelCase", deny_unknown_fields)]
enum Action {
    ModelStatus,
    RetryModels,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Request {
    scope: Option<String>,
    action: Action,
}

// Keep progress polling independent of the session index and task contents.
pub(super) async fn manage(
    State(state): State<AppState>,
    Json(request): Json<Request>,
) -> ApiResult {
    blocking::query(state.query_capacity.clone(), move || {
        let current = scope(&state)?;
        let worker = &state.readonly.memory_models;
        let mut status = worker.status.lock().map_err(|_| unavailable())?;
        if matches!(request.action, Action::RetryModels) {
            if request.scope.as_ref() != Some(&current) || !matches!(*status, Status::Failed { .. })
            {
                return Err(changed());
            }
            *status = Status::Checking;
            worker.wake.notify_one();
        }
        json_value(json!({"scope":current,"data":*status}))
    })
    .await
}
