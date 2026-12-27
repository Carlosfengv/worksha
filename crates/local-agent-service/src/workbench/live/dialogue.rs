//! Only the authenticated V2 service that owns this native session may append.
//! Private ACP processes and the old manually supplied server are not fallback routes.
use super::{Server, Session, gateway, read_json, unavailable, v2};
use crate::{
    AppState,
    agent_adapters::conversation as adapter,
    workbench::{
        Agent, Error, Workbench, conflict,
        conversation::{Route, Target, Turn, stopped},
        files, opencode,
        operations::unknown,
        recipient,
    },
};
use serde_json::{Value, json};
use std::{path::Path, process::Stdio, time::Duration};
use tokio::{process::Command, time};

mod model;

const CHANGED: &str = "OpenCode 服务、目录、模型或原会话已变化，请重新打开对话";
const VERSION: &str = "请启动签名有效的 OpenCode Desktop 2.x 本机服务";
const BUSY: &str = "OpenCode 会话正在执行或仍有消息排队，请在原客户端核对";
const PERMISSIONS: &str =
    "原会话未明确禁用工具，可能自动执行命令或修改文件。请回 OpenCode 继续，或在这里新建文本对话。";

fn restricted() -> Value {
    json!([{"action":"*","resource":"*","effect":"deny"}])
}

fn session(data: &Value, target: &Target) -> Result<Session, Error> {
    verify_session(data, &target.native, &target.directory)
}

fn verify_session(data: &Value, id: &str, directory: &Path) -> Result<Session, Error> {
    let session = Session::read(data)
        .filter(|s| {
            s.id == id
                && Path::new(&s.directory) == directory
                && s.created > 0
                && data["parentID"].is_null()
                && data["time"]["archived"].is_null()
        })
        .ok_or_else(|| conflict(CHANGED))?;
    if data["permissions"] != restricted() {
        return Err(conflict(PERMISSIONS));
    }
    Ok(session)
}

#[test]
fn require_same_primary_session_and_deny_all_tools() {
    let id = "ses_fixture";
    let path = Path::new("/project");
    let mut native = json!({"id":id,"location":{"directory":"/project"},"time":{"created":1234},"permissions":restricted()});
    assert!(verify_session(&native, id, path).is_ok());
    assert!(verify_session(&native, "ses_other", path).is_err());
    assert!(verify_session(&native, id, Path::new("/other")).is_err());
    for ambiguous in [
        json!({"parentID":"ses_other"}),
        json!({"time":{"created":1234,"archived":1235}}),
        json!({"permissions":null}),
        json!({"permissions":[]}),
        json!({"permissions":[{"effect":"allow","action":"*","resource":"*"}]}),
    ] {
        let mut altered = native.clone();
        altered
            .as_object_mut()
            .unwrap()
            .extend(ambiguous.as_object().unwrap().clone());
        assert!(verify_session(&altered, id, path).is_err());
    }
    native["time"]["created"] = json!(0);
    assert!(verify_session(&native, id, path).is_err());
}

async fn require_idle(server: &Server, id: &str) -> Result<(), Error> {
    let statuses = server.statuses().await?;
    if server.phase(statuses.as_object().ok_or_else(unavailable)?.get(id)) != "idle"
        || !server
            .pending(id)
            .await?
            .as_array()
            .is_some_and(Vec::is_empty)
        || !server
            .session_data(&format!("/session/{id}/inbox"))
            .await?
            .as_array()
            .is_some_and(Vec::is_empty)
    {
        return Err(conflict(BUSY));
    }
    Ok(())
}

async fn history(server: &Server, target: &Target, model: &str) -> Result<String, Error> {
    let native = server
        .session_data(&format!("/session/{}", target.native))
        .await?;
    let s = session(&native, target)?;
    if v2::route(&native).as_deref() != Some(model) {
        return Err(conflict(CHANGED));
    }
    require_idle(server, &target.native).await?;
    Ok(format!("{}:{}", s.created, s.updated))
}

async fn checked(
    state: &AppState,
    bench: &Workbench,
    target: &Target,
) -> Result<(Route, Server), Error> {
    if !opencode::native_id(&target.native, "ses_") {
        return Err(conflict(CHANGED));
    }
    let (mut server, version) = v2::discover(&bench.source_home, &state.host).await?;
    let identity = server.v2.as_ref().ok_or_else(unavailable)?;
    let pid = identity.pid();
    if !adapter::compatible("opencode", &version) {
        return Err(conflict(VERSION));
    }
    let output = time::timeout(
        Duration::from_secs(2),
        Command::new("/bin/ps")
            .env_clear()
            .args(["-p", &pid.to_string(), "-o", "comm="])
            .stdin(Stdio::null())
            .kill_on_drop(true)
            .output(),
    )
    .await
    .ok()
    .and_then(Result::ok)
    .filter(|o| o.status.success())
    .ok_or_else(unavailable)?;
    let path = Path::new(
        std::str::from_utf8(&output.stdout)
            .map_err(|_| unavailable())?
            .trim(),
    );
    let signed = adapter::verify("opencode", path)
        .await
        .ok_or_else(|| conflict(VERSION))?;
    identity.confirm_running()?;
    let info = server.get("/api/info").await?;
    if info["pid"] != pid || info["version"] != version {
        return Err(conflict(CHANGED));
    }
    server.directory = Some(target.directory.to_string_lossy().into_owned());
    let requested = if target.existing {
        let native = server
            .session_data(&format!("/session/{}", target.native))
            .await?;
        session(&native, target)?;
        Some(v2::route(&native).ok_or_else(|| conflict(CHANGED))?)
    } else {
        match recipient::catalog(state, bench, Agent::Opencode).await? {
            Some(catalog) => Some(catalog.opencode_model(target.choice.as_deref())?),
            None if target.choice.is_none() => None,
            None => return Err(conflict(CHANGED)),
        }
    };
    let managed = target.choice.is_some() || (!target.existing && requested.is_some());
    let model::Ready {
        model,
        provider_info,
        settings,
    } = model::load(&server, requested, || target.check(state, bench)).await?;
    let (provider, id) = model.split_once('/').ok_or_else(unavailable)?;
    let scope = gateway::classify(&provider_info, &state.gateway.host);
    gateway::require_scope(scope)?;
    let provider_url = provider_info["settings"]["baseURL"].as_str();
    let pin = match scope {
        gateway::Scope::Current => {
            // Re-read after initialization. A stale choice or a changed binding
            // must never inherit the authorization from the original catalog.
            let catalog = recipient::catalog(state, bench, Agent::Opencode)
                .await?
                .ok_or_else(|| conflict(CHANGED))?;
            if catalog.group.as_deref() != Some(provider) {
                return Err(conflict(CHANGED));
            }
            let p = catalog.resolve(
                target.choice.as_deref(),
                id,
                provider_url.ok_or_else(|| conflict(CHANGED))?,
            )?;
            if p.alias != id {
                return Err(conflict(CHANGED));
            }
            Some(p)
        }
        gateway::Scope::External if !managed => None,
        _ => return Err(conflict(CHANGED)),
    };
    let endpoint = match &pin {
        Some(p) => p.origin.clone(),
        None => recipient::origin(
            settings["baseURL"]
                .as_str()
                .or(provider_url)
                .ok_or_else(|| conflict("无法核对 OpenCode 接收方"))?,
        )
        .ok_or_else(|| conflict(CHANGED))?,
    };
    let history = if target.existing {
        history(&server, target, &model).await?
    } else {
        String::new()
    };
    let identity = files::hash(
        json!([
            pid,
            signed,
            server.base,
            provider_info,
            settings,
            pin.as_ref().map(|p| &p.key),
            server.password.as_str()
        ])
        .to_string()
        .as_bytes(),
    );
    Ok((
        Route {
            model,
            version,
            endpoint,
            pin,
            identity,
            history,
        },
        server,
    ))
}

pub(in crate::workbench) async fn inspect(
    state: &AppState,
    bench: &Workbench,
    target: &Target,
) -> Result<Route, Error> {
    checked(state, bench, target).await.map(|r| r.0)
}

fn interrupted(reply: &Value) -> bool {
    // Unlike session reads, the V2 interrupt response is a top-level object.
    reply
        .get("interrupted")
        .or_else(|| reply.pointer("/data/interrupted"))
        == Some(&Value::Bool(true))
}

#[test]
fn stop_requires_positive_acknowledgement() {
    assert!(interrupted(&json!({"interrupted":true})));
    assert!(interrupted(&json!({"data":{"interrupted":true}})));
    assert!(!interrupted(&json!({"interrupted":false})));
    assert!(!interrupted(&json!({"data":{}})));
}

async fn interrupt(server: &Server, path: &str, message: &str) -> Result<String, Error> {
    let history = server
        .session_data(&format!("{path}/message?limit=24"))
        .await?;
    let items = history.as_array().ok_or_else(unknown)?;
    if items
        .iter()
        .find(|m| m["type"] == "user")
        .is_none_or(|m| m["id"] != message)
        || items.first().is_none_or(|m| m["type"] == "idle")
        || !server
            .session_data(&format!("{path}/inbox"))
            .await?
            .as_array()
            .is_some_and(Vec::is_empty)
    {
        return Err(unknown());
    }
    let reply = server
        .post(&format!("/api{path}/interrupt?resume=false"), json!({}))
        .await?;
    if interrupted(&read_json(reply, 65536).await?) {
        Err(stopped())
    } else {
        Err(unknown())
    }
}

pub(in crate::workbench) async fn send(turn: &Turn) -> Result<String, Error> {
    let target = &turn.target;
    let (route, server) = checked(&turn.state, &turn.bench, target).await?;
    if route != turn.route {
        return Err(conflict(CHANGED));
    }
    let path = format!("/session/{}", target.native);
    turn.validate()?;
    if !target.existing {
        let (provider, model) = route.model.split_once('/').ok_or_else(unavailable)?;
        let response=server.post("/api/session",json!({
            "id":target.native,"title":local_agent_core::sessions::sanitize_label(turn.text.lines().next().unwrap_or_default(),72),
            "location":{"directory":target.directory},"agent":"build",
            "model":{"providerID":provider,"id":model},"permissions":restricted()
        })).await.map_err(|_|unknown())?;
        let native = read_json(response, 262144).await?;
        session(&native["data"], target)?;
    }
    let previous = history(&server, target, &route.model).await?;
    if target.existing && previous != route.history {
        return Err(conflict(CHANGED));
    }
    let message = format!("msg_{}", turn.operation.replace('-', ""));
    turn.validate()?;
    let response = server
        .post(
            &format!("/api{path}/prompt"),
            json!({"id":message,"text":turn.text}),
        )
        .await
        .map_err(|_| unknown())?;
    let receipt = read_json(response, 131072).await?;
    if receipt["data"]["id"] != message || receipt["data"]["sessionID"] != target.native {
        return Err(unknown());
    }
    let mut tick = time::interval(Duration::from_millis(350));
    let mut stop = turn.stop.clone();
    loop {
        tokio::select! {
            _=stop.changed()=>return interrupt(&server,&path,&message).await,
            _=tick.tick()=>{}
        }
        if turn.validate().is_err() {
            return interrupt(&server, &path, &message).await;
        }
        let history = server
            .session_data(&format!("{path}/message?limit=24"))
            .await?;
        let rows = history.as_array().ok_or_else(unknown)?;
        let Some(index) = rows
            .iter()
            .position(|row| row["id"] == message && row["type"] == "user")
        else {
            continue;
        };
        let answers = &rows[..index];
        if answers.iter().any(|row| row["type"] == "user") {
            return Err(unknown());
        }
        let text = answers
            .iter()
            .rev()
            .filter(|row| row["type"] == "assistant")
            .flat_map(|row| row["content"].as_array().into_iter().flatten())
            .filter(|part| part["type"] == "text")
            .filter_map(|part| part["text"].as_str())
            .collect::<String>();
        if !text.is_empty() && turn.update(&text).is_err() {
            return interrupt(&server, &path, &message).await;
        }
        if let Some(end) = answers.iter().find(|row| row["type"] == "idle") {
            if end["outcome"] != "succeeded" || text.is_empty() {
                return Err(conflict("OpenCode 未完成文本回复，请核对原会话与模型状态"));
            }
            let mut updated = target.clone();
            updated.existing = true;
            let now = inspect(&turn.state, &turn.bench, &updated).await?;
            if now.identity != route.identity || now.model != route.model {
                return Err(unknown());
            }
            return Ok(now.history);
        }
    }
}
