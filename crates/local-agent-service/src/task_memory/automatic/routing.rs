//! Internal use of a published gateway route. No client token, HTTP listener or
//! simulated native conversation is needed. The normal router owns every attempt.
use super::*;
use crate::{gateway::dynamic, observation::proxy};
use axum::{
    body::{Body, to_bytes},
    extract::Request,
};
use local_agent_core::{Store, model_services::ServiceSelection};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

pub(super) fn attached(
    state: &AppState,
    store: &Store,
    configs: &[local_agent_core::providers::config::NativeConfig],
) -> Result<HashMap<String, dynamic::Context>> {
    let mut routes = HashMap::new();
    for service in store
        .model_service_attachments()
        .map_err(|_| unavailable())?
    {
        let Some(binding) = store
            .dynamic_binding(&service.binding_id)
            .map_err(|_| unavailable())?
        else {
            continue;
        };
        // Never reuse member, plugin, chat-key or remote gateway authority.
        if crate::agent_adapters::native(&binding.agent_id).is_ok()
            && configs.iter().any(|c| {
                c.agent_id == binding.agent_id
                    && c.path == binding.scope
                    && c.error.is_none()
                    && c.endpoint.as_ref() == Some(&dynamic::configured_endpoint(state, &binding))
            })
        {
            routes.insert(
                service.service_id.clone(),
                dynamic::Context {
                    binding,
                    service: Some(service),
                },
            );
        }
    }
    Ok(routes)
}

#[derive(Clone)]
pub(crate) struct Organization {
    started: Arc<AtomicBool>,
    grant: Grant,
    digest: String,
    change: u64,
    pub(crate) session: String,
}

impl Organization {
    // All fallback attempts share this latch. An upstream 429/503 must never
    // be confused with refusal by our own gateway before dispatch.
    pub(crate) fn mark_started(&self) {
        self.started.store(true, Ordering::Release);
    }

    pub(crate) fn permits(&self, service: Option<&ServiceSelection>) -> bool {
        service.is_some_and(|s| {
            s.service_version_id == self.grant.config.organizer
                && s.upstream_account.is_none()
                && s.nested_route.is_empty()
        })
    }

    // Every candidate, including a fallback after a slow failure, needs a live grant.
    pub(crate) async fn authorized(
        &self,
        state: &AppState,
        service: Option<&ServiceSelection>,
        provider: &Provider,
    ) -> bool {
        if !self.permits(service) {
            return false;
        }
        let Some(service) = service else { return false };
        let Ok(_permit) = crate::iam::memory_reader(state, self.grant.owner).await else {
            return false;
        };
        let state = state.clone();
        let this = self.clone();
        let model = service.model_id.clone();
        let fingerprint = local_agent_core::providers::fingerprint(provider);
        matches!(
            blocking::run(move || {
                let ctx = Context::open(&state, Some(&this.grant.scope))?;
                ctx.publish(|| {
                    let rule = current(&ctx, &this.grant.config.project_id, &this.grant)?;
                    if rule.change != this.change
                        || rule.digest.as_ref() != Some(&this.digest)
                        || !destination(
                            &services(&state)?,
                            &rule.config.organizer,
                            &model,
                            &fingerprint,
                        )
                    {
                        return Err(changed());
                    }
                    Ok(())
                })
            })
            .await,
            Ok(Ok(()))
        )
    }
}

pub(super) async fn dispatch(
    state: &AppState,
    context: dynamic::Context,
    batch: &generation::Batch,
) -> std::result::Result<Option<String>, &'static str> {
    let Ok(_archive) = state.gateway.route_archive.try_read() else {
        return Ok(None);
    };
    let model = context
        .service
        .as_ref()
        .ok_or("服务未接入")?
        .client_model_id_for(&context.binding.agent_id, local_agent_core::routing::ALIAS);
    let body = json!({"model":model,"max_tokens":batch.output,"stream":false,
        "messages":[{"role":"user","content":batch.prompt}]});
    let mut request = Request::new(Body::from(body.to_string()));
    *request.method_mut() = axum::http::Method::POST;
    let provider = context.binding.target.provider.clone();
    request.extensions_mut().insert(context);
    let started = Arc::new(AtomicBool::new(false));
    request.extensions_mut().insert(Organization {
        started: started.clone(),
        grant: batch.grant.clone(),
        digest: batch.digest.clone(),
        change: batch.change,
        session: format!("task-memory:{}", Uuid::new_v4()),
    });
    let response = proxy::forward(
        state.clone(),
        proxy::Forward {
            agent: "task-memory".into(),
            agent_product_id: None,
            diagnostic_connection: None,
            revision: provider.revision,
            provider,
            client_protocol: "messages".into(),
            credential: None,
            managed: true,
            models: vec![],
        },
        request,
    )
    .await;
    if matches!(response.status().as_u16(), 429 | 503) && !started.load(Ordering::Acquire) {
        return Ok(None);
    }
    if !response.status().is_success() {
        return Err("动态路由未完成，请检查授权、路由记录及服务额度");
    }
    let bytes = to_bytes(response.into_body(), 256 * 1024)
        .await
        .map_err(|_| "读取模型回复失败或超长")?;
    let value = serde_json::from_slice(&bytes).map_err(|_| "服务返回格式异常")?;
    let answer = crate::gateway::protocol::Answer::parse("messages", &value)
        .map_err(|_| "模型回复不完整")?;
    generation::answer_text(answer).map(Some)
}
