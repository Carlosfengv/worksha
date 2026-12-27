//! An OpenCode location loads its providers asynchronously. A non-null
//! default can still belong to a built-in provider while plugins are starting.
use super::{CHANGED, Error, Server, conflict, gateway, unavailable};

#[cfg(test)]
mod tests;
use serde_json::Value;
use tokio::time::{self, Duration};

const NOT_READY: &str = "OpenCode 尚未加载指定模型，请核对项目中的模型配置后重试";
const POLL_MS: [u64; 5] = [0, 120, 240, 480, 960];

pub(super) struct Ready {
    pub model: String,
    pub provider_info: Value,
    pub settings: Value,
}

async fn metadata(server: &Server, path: &str) -> Result<Value, Error> {
    let mut response = server.get(path).await?;
    if let Some(location) = response.get("location")
        && location["directory"].as_str() != server.directory.as_deref()
    {
        return Err(conflict(CHANGED));
    }
    response
        .get_mut("data")
        .map(Value::take)
        .ok_or_else(unavailable)
}

/// Only retry incomplete read-only snapshots. Never retry a conflicting
/// endpoint, a disabled model, a transport error, creation or prompt submission.
pub(super) async fn load(
    server: &Server,
    requested: Option<String>,
    validate: impl Fn() -> Result<(), Error>,
) -> Result<Ready, Error> {
    time::timeout(
        super::super::REQUEST_TIMEOUT,
        read_ready(server, requested, validate),
    )
    .await
    .map_err(|_| conflict(NOT_READY))?
}

async fn read_ready(
    server: &Server,
    mut requested: Option<String>,
    validate: impl Fn() -> Result<(), Error>,
) -> Result<Ready, Error> {
    for delay in POLL_MS {
        if delay != 0 {
            time::sleep(Duration::from_millis(delay)).await;
        }
        validate()?;
        if requested.is_none() {
            let default = metadata(server, "/api/model/default").await?;
            if default.is_null() {
                continue;
            }
            let provider = default["providerID"]
                .as_str()
                .filter(|id| gateway::valid_provider(id))
                .ok_or_else(unavailable)?;
            let id = default["id"].as_str().ok_or_else(unavailable)?;
            requested = Some(format!("{provider}/{id}"));
        }
        let model = requested.as_deref().ok_or_else(unavailable)?;
        let (provider, id) = model.split_once('/').ok_or_else(unavailable)?;
        if !gateway::valid_provider(provider)
            || id.is_empty()
            || model.len() > 250
            || model.chars().any(char::is_control)
        {
            return Err(conflict(CHANGED));
        }
        let models = metadata(server, "/api/model").await?;
        if models.is_null() {
            continue;
        }
        let mut matches = models
            .as_array()
            .ok_or_else(unavailable)?
            .iter()
            .filter(|m| m["providerID"] == provider && m["id"] == id);
        let Some(current) = matches.next() else {
            continue;
        };
        if matches.next().is_some() {
            return Err(conflict(CHANGED));
        }
        if current["enabled"] != true {
            return Err(conflict("OpenCode 原模型未启用，请在原客户端核对"));
        }
        let provider_info = metadata(server, &format!("/api/provider/{provider}")).await?;
        if provider_info.is_null() {
            continue;
        }
        let settings = &current["settings"];
        let expected = &provider_info["settings"]["baseURL"];
        let actual = &settings["baseURL"];
        if provider_info["id"] != provider
            || (!expected.is_null() && !expected.is_string())
            || (!actual.is_null() && !actual.is_string())
            || (!expected.is_null() && !actual.is_null() && expected != actual)
        {
            return Err(conflict(CHANGED));
        }
        validate()?;
        return Ok(Ready {
            model: model.to_owned(),
            provider_info,
            settings: settings.clone(),
        });
    }
    Err(conflict(if requested.is_none() {
        "请先在 OpenCode 设置可用的默认模型"
    } else {
        NOT_READY
    }))
}
