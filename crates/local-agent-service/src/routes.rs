use crate::{AppState, observation, projects, sessions, settings};
use axum::{Router, middleware, routing::get};

mod admission;
pub(crate) use admission::Routes;

pub(crate) fn management(state: AppState) -> Router {
    Routes::global()
        .route(
            "/api/observation/loop-guards",
            get(observation::loop_guards::alerts),
        )
        .route(
            "/api/observation/loop-guards/override",
            axum::routing::post(observation::loop_guards::release),
        )
        .permanent(
            "/api/builtin-plugins",
            get(crate::plugin_host::builtin::catalog),
        )
        .permanent(
            "/api/builtin-plugins/changes",
            axum::routing::post(crate::plugin_host::builtin::change),
        )
        .permanent(
            "/api/builtin-plugins/operations",
            axum::routing::post(crate::plugin_host::builtin::operation),
        )
        .route("/api/domain/catalog", get(crate::domain::catalog))
        .route("/api/domain/directory", get(crate::domain::directory))
        .route(
            "/api/domain/source-authorize",
            axum::routing::post(crate::domain::authorize_source),
        )
        .route(
            "/api/domain/consent",
            axum::routing::post(crate::domain::consent),
        )
        .route(
            "/api/domain/consent-review",
            axum::routing::post(crate::domain::prepare_consent),
        )
        .recovery(
            "/api/local-tokens/protocol",
            get(crate::local_tokens::protocol),
            axum::http::Method::GET,
        )
        .recovery(
            "/api/local-tokens/query",
            axum::routing::post(crate::local_tokens::query),
            axum::http::Method::POST,
        )
        .route(
            "/api/local-tokens/continue",
            axum::routing::post(crate::local_tokens::resume),
        )
        .recovery(
            "/api/local-tokens/cancel",
            axum::routing::post(crate::local_tokens::cancel),
            axum::http::Method::POST,
        )
        .merge_host(crate::plugin_host::external::api::routes())
        .merge_host(crate::plugin_host::external::advanced::api::routes())
        .route(
            "/api/iam-client",
            get(crate::iam::client::view)
                .post(crate::iam::client::action)
                .layer(axum::extract::DefaultBodyLimit::max(4096)),
        )
        .route(
            "/api/iam-client/bindings",
            axum::routing::post(crate::iam::client::binding::prepare)
                .layer(axum::extract::DefaultBodyLimit::max(4096)),
        )
        .route("/api/gateway-lan", get(crate::lan::status))
        .route(
            "/api/gateway-lan/operations",
            axum::routing::post(crate::lan::commit_operation),
        )
        .recovery(
            "/api/gateway-lan/operations/{id}",
            get(crate::lan::operation),
            axum::http::Method::GET,
        )
        .route(
            "/api/gateway-lan/clients",
            axum::routing::post(crate::lan::create),
        )
        .recovery(
            "/api/gateway-lan/clients/{id}/revoke",
            axum::routing::post(crate::lan::revoke),
            axum::http::Method::POST,
        )
        .route(
            "/api/associated-costs",
            get(crate::associated_costs::details),
        )
        .permanent("/api/snapshot", get(settings::snapshot))
        .route("/api/settings", axum::routing::put(settings::save_settings))
        .route(
            "/api/settings/native-storage",
            get(settings::native_storage::status)
                .put(settings::native_storage::save)
                .layer(axum::extract::DefaultBodyLimit::max(16 * 1024)),
        )
        .route(
            "/api/settings/request-capture",
            get(observation::capture_settings).put(observation::save_capture_settings),
        )
        .route(
            "/api/settings/route-archive",
            axum::routing::post(settings::route_archive),
        )
        .route(
            "/api/settings/retention-preview",
            get(settings::retention_preview),
        )
        .route(
            "/api/settings/retention-inventory",
            get(settings::retention_inventory),
        )
        .recovery(
            "/api/settings/scoped/operations/{id}",
            get(settings::scoped_operation),
            axum::http::Method::GET,
        )
        .recovery(
            "/api/settings/operations/{id}",
            get(settings::settings_operation),
            axum::http::Method::GET,
        )
        .permanent(
            "/api/session-sources",
            axum::routing::put(sessions::save_source),
        )
        .route("/api/domain/capabilities", get(crate::domain::capabilities))
        .route(
            "/api/observation/bindings",
            axum::routing::put(observation::save_binding),
        )
        .route(
            "/api/agents/installations",
            get(crate::providers::versions::list).post(crate::providers::versions::choose),
        )
        .merge(crate::workbench::routes())
        .route(
            "/api/agents/versions",
            axum::routing::post(crate::providers::versions::manage),
        )
        .route(
            "/api/agents/{agent}/bridge",
            axum::routing::post(crate::agent_adapters::bridge::manage),
        )
        .route(
            "/api/agents/{agent}/cli",
            axum::routing::post(crate::agent_adapters::bridge::read),
        )
        .merge(crate::agent_connections::routes())
        .merge(crate::agent_connections::gateway_routes())
        .merge(crate::model_services::routes())
        .merge(crate::providers::routes())
        .merge(crate::providers::dynamic_routes())
        .merge(crate::plugin_host::external::catalog::api::routes())
        .merge(crate::sessions::routes())
        .merge(crate::sessions::mcp_routes())
        .merge(crate::task_memory::routes())
        .merge(observation::overview_routes())
        .merge(observation::request_routes())
        .merge(observation::telemetry::routes())
        .merge(projects::routes())
        .guarded(state.clone(), true)
        .layer(middleware::from_fn_with_state(
            state.clone(),
            crate::iam::guard,
        ))
        .layer(middleware::from_fn_with_state(
            state.clone(),
            crate::api::authorize,
        ))
        .layer(middleware::from_fn(admission::management_fallback))
        .merge(crate::iam::routes(state.clone()))
        .merge(observation::capture_routes().guarded(state.clone(), false))
        .merge(crate::task_memory::mcp_routes().guarded(state.clone(), false))
        .with_state(state)
}

pub(crate) fn lan(state: AppState) -> Router {
    let mut routes = crate::lan::routes();
    if state.gateway.lan.member_enabled() {
        routes = routes.merge(crate::iam::member_gateway::routes());
    }
    routes.guarded(state.clone(), true).with_state(state)
}

pub(crate) fn gateway(state: AppState) -> Router {
    crate::gateway::routes()
        .guarded(state.clone(), true)
        .with_state(state)
}
