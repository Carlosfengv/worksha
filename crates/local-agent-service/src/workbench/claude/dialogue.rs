//! Explicitly text-only. Use documented print-mode flags, never subscription
//! credentials, the internal SDK approval protocol, or a shell.
use super::{Frames, occupied};
use crate::{
    AppState,
    agent_adapters::conversation as adapter,
    workbench::{
        Agent, Error, Workbench, claude_config, conflict,
        conversation::{Route, Target, Turn, stopped},
        files, identifier,
        operations::unknown,
        recipient, route_error,
    },
};
use std::{fs, path::PathBuf, process::Stdio, time::Duration};
use tokio::{
    io::{AsyncWriteExt, BufReader},
    process::Command,
    time,
};
use zeroize::Zeroizing;

const AUTH: &str = "请配置本人直接计费的 Anthropic API Key，或使用当前 Worksha 网关中的官方 Claude 模型。其他模型请选 OpenCode。";
const VERSION: &str = "请安装签名有效、支持受限文本模式的 Claude Code 2.1.259 或更高的 2.x 版本";
const CHANGED: &str = "原 Claude Code 会话、项目或模型已变化，请重新核对";
fn stamp(bench: &Workbench, target: &Target) -> Result<String, Error> {
    identifier(&target.native)?;
    for name in [".claude/projects", ".claude/sessions"] {
        files::checked_path(&bench.source_home.join(name)).map_err(|_| conflict(CHANGED))?;
    }
    if occupied(bench, &target.native)? {
        return Err(conflict(
            "原生 Claude Code 正在使用这条会话，请先退出原会话",
        ));
    }
    let root = bench.source_home.join(".claude/projects");
    let mut found = None;
    let entries = match fs::read_dir(&root) {
        Ok(entries) => entries,
        Err(e) if !target.existing && e.kind() == std::io::ErrorKind::NotFound => {
            return Ok(String::new());
        }
        Err(_) => return Err(conflict(CHANGED)),
    };
    for entry in entries {
        let path = entry
            .map_err(|_| conflict(CHANGED))?
            .path()
            .join(format!("{}.jsonl", target.native));
        if path.try_exists().map_err(|_| conflict(CHANGED))? {
            if found.is_some() || path.canonicalize().ok().as_ref() != Some(&path) {
                return Err(conflict(CHANGED));
            }
            found = Some(adapter::identity(&path).ok_or_else(|| conflict(CHANGED))?);
        }
    }
    match (found, target.existing) {
        (Some(stamp), true) => Ok(stamp),
        (None, false) => Ok(String::new()),
        _ => Err(conflict(CHANGED)),
    }
}

fn fingerprint(bench: &Workbench) -> Result<String, Error> {
    let doc = claude_config::source(&bench.source_home).map_err(route_error)?;
    Ok(files::hash(doc.to_string().as_bytes()))
}

fn destination(config: &mut claude_config::Config, model: &str) -> Result<&'static str, Error> {
    let get = |k: &str| config.env.get(k).map(String::as_str).unwrap_or_default();
    let endpoint = get("ANTHROPIC_BASE_URL").trim_end_matches('/');
    if !get("ANTHROPIC_CUSTOM_HEADERS").is_empty()
        || config.credential.is_some()
        || !get("ANTHROPIC_AUTH_TOKEN").is_empty()
        || !get("ANTHROPIC_API_KEY").starts_with("sk-ant-api")
        || !matches!(endpoint, "" | "https://api.anthropic.com")
        || !(model.starts_with("claude-") || matches!(model, "sonnet" | "opus" | "haiku" | "fable"))
    {
        return Err(conflict(AUTH));
    }
    config.env.insert(
        "ANTHROPIC_BASE_URL".into(),
        "https://api.anthropic.com".into(),
    );
    Ok("https://api.anthropic.com")
}

#[test]
fn embedded_route_requires_personal_api_endpoint() {
    let mut config = claude_config::Config {
        env: Default::default(),
        credential: None,
    };
    assert!(destination(&mut config, "sonnet").is_err());
    config
        .env
        .insert("ANTHROPIC_API_KEY".into(), "sk-ant-api-fixture".into());
    assert!(destination(&mut config, "sonnet").is_ok());
    config.env.insert(
        "ANTHROPIC_BASE_URL".into(),
        "https://api.anthropic.com.example.invalid".into(),
    );
    assert!(destination(&mut config, "sonnet").is_err());
    config.env.remove("ANTHROPIC_BASE_URL");
    config
        .env
        .insert("ANTHROPIC_AUTH_TOKEN".into(), "subscription-fixture".into());
    assert!(destination(&mut config, "sonnet").is_err());
    config.env.remove("ANTHROPIC_AUTH_TOKEN");
    assert!(destination(&mut config, "deepseek-flash").is_err());
    config.credential = Some("unverified-helper".into());
    assert!(destination(&mut config, "sonnet").is_err());
}

fn binary(state: &AppState) -> Result<PathBuf, Error> {
    crate::providers::inventory::conversation_cli(&state.plugins.agent_versions_dir(), "claude")
        .map_err(conflict)?
        .and_then(|p| p.canonicalize().ok())
        .ok_or_else(|| conflict(VERSION))
}
async fn checked(
    state: &AppState,
    bench: &Workbench,
    target: &Target,
) -> Result<(Route, PathBuf, claude_config::Config), Error> {
    let path = binary(state)?;
    let identity = adapter::verify("claude", &path)
        .await
        .ok_or_else(|| conflict(VERSION))?;
    let output = time::timeout(
        Duration::from_secs(5),
        Command::new(&path)
            .env_clear()
            .env("HOME", &bench.source_home)
            .env("DISABLE_AUTOUPDATER", "1")
            .arg("--version")
            .current_dir("/")
            .stdin(Stdio::null())
            .kill_on_drop(true)
            .output(),
    )
    .await
    .ok()
    .and_then(Result::ok)
    .filter(|o| o.status.success())
    .ok_or_else(|| conflict(VERSION))?;
    let version = String::from_utf8_lossy(&output.stdout)
        .split_whitespace()
        .next()
        .unwrap_or("")
        .to_owned();
    if !adapter::compatible("claude", &version) {
        return Err(conflict(VERSION));
    }
    let doc = claude_config::source(&bench.source_home).map_err(route_error)?;
    let selected = claude_config::model(&doc).map_err(route_error)?;
    let mut config =
        claude_config::load(&doc, &bench.source_home, selected).map_err(|_| conflict(AUTH))?;
    let fingerprint = files::hash(doc.to_string().as_bytes());
    let (endpoint, model, pin) = if let Some(reference) = config.credential.as_ref() {
        config
            .require_current(&state.gateway.host)
            .map_err(conflict)?;
        let catalog = recipient::catalog(state, bench, Agent::Claude)
            .await?
            .ok_or_else(|| conflict(AUTH))?;
        if catalog.reference.as_ref() != Some(reference)
            || config.env.contains_key("ANTHROPIC_CUSTOM_HEADERS")
        {
            return Err(conflict(AUTH));
        }
        let pin = catalog.resolve(
            target.choice.as_deref(),
            selected,
            config
                .env
                .get("ANTHROPIC_BASE_URL")
                .ok_or_else(|| conflict(AUTH))?,
        )?;
        (pin.origin.clone(), pin.alias.clone(), Some(pin))
    } else {
        if target.choice.is_some() {
            return Err(conflict(CHANGED));
        }
        (
            destination(&mut config, selected)?.to_owned(),
            selected.to_string(),
            None,
        )
    };
    Ok((
        Route {
            model,
            endpoint,
            version,
            identity: format!(
                "{identity}/{}/{fingerprint}",
                pin.as_ref().map_or("", |p| p.key.as_str())
            ),
            pin,
            history: stamp(bench, target)?,
        },
        path,
        config,
    ))
}
pub(in crate::workbench) async fn inspect(
    state: &AppState,
    bench: &Workbench,
    target: &Target,
) -> Result<Route, Error> {
    checked(state, bench, target).await.map(|r| r.0)
}

pub(in crate::workbench) async fn send(turn: &Turn) -> Result<String, Error> {
    let target = &turn.target;
    let (route, path, config) = checked(&turn.state, &turn.bench, target).await?;
    if route != turn.route {
        return Err(conflict(CHANGED));
    }
    let mut cmd = Command::new(&path);
    cmd.env_clear().envs(&config.env);
    // Only the gateway's own local credential may be handed to the official
    // binary. Never execute a helper string from user settings.
    let local = match config.credential.as_ref() {
        Some(reference) => Some(
            crate::blocking::secret(turn.state.credentials.clone(), reference.clone())
                .await
                .map_err(|_| conflict(AUTH))?,
        ),
        None => None,
    };
    if let Some(key) = local.as_deref() {
        let key = std::str::from_utf8(key)
            .ok()
            .filter(|s| !s.is_empty() && !s.chars().any(char::is_control))
            .ok_or_else(|| conflict(AUTH))?;
        cmd.env("ANTHROPIC_API_KEY", key);
        cmd.env(
            "ANTHROPIC_CUSTOM_HEADERS",
            format!("x-local-agent-session-id: {}", target.native),
        );
    }
    cmd.env("HOME", &turn.bench.source_home)
        .env("CLAUDE_CONFIG_DIR", turn.bench.source_home.join(".claude"))
        .env("PATH", "/usr/bin:/bin")
        .env("DISABLE_AUTOUPDATER", "1")
        .env("CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC", "1")
        .env("CLAUDE_CODE_DISABLE_BACKGROUND_TASKS", "1")
        .current_dir(&target.directory)
        .kill_on_drop(true)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .args([
            "--bare",
            "--restricted",
            "--strict-mcp-config",
            "--tools",
            "",
            "--permission-prompts",
            "none",
            "--input-format",
            "text",
            "--output-format",
            "stream-json",
            "--include-partial-messages",
            "--verbose",
            "--model",
            &route.model,
            if target.existing {
                "--resume"
            } else {
                "--session-id"
            },
            &target.native,
            "-p",
        ]);
    turn.validate()?;
    if binary(&turn.state)? != path
        || !adapter::identity(&path).is_some_and(|id| route.identity.starts_with(&format!("{id}/")))
        || !route.identity.ends_with(&fingerprint(&turn.bench)?)
        || stamp(&turn.bench, target)? != route.history
    {
        return Err(conflict(CHANGED));
    }
    let mut child = cmd.spawn().map_err(|_| conflict(VERSION))?;
    let mut stop = turn.stop.clone();
    let mut stdin = child.stdin.take().ok_or_else(unknown)?;
    stdin
        .write_all(turn.text.as_bytes())
        .await
        .map_err(|_| unknown())?;
    drop(stdin);
    let mut frames = Frames {
        reader: BufReader::new(child.stdout.take().ok_or_else(unknown)?),
        buffer: vec![],
    };
    let mut initialized = false;
    let mut text = Zeroizing::new(String::new());
    let mut tick = time::interval(Duration::from_millis(300));
    loop {
        tokio::select! {
            biased;
            _=stop.changed()=>{
                child.kill().await.map_err(|_|unknown())?;
                return Err(stopped())
            }
            _=tick.tick()=>{
                turn.validate()?;
                if !route.identity.ends_with(&fingerprint(&turn.bench)?){return Err(unknown())}
            },
            result=frames.next()=>{
                let frame=result.map_err(|_|unknown())?;
                if frame["session_id"].as_str().is_some_and(|id| id!=target.native){return Err(unknown())}
                match frame["type"].as_str(){
                    Some("system") if frame["subtype"]=="init"=>{
                        if frame["session_id"]!=target.native || !frame["tools"].as_array().is_some_and(Vec::is_empty)
                          || !frame["mcp_servers"].as_array().is_some_and(Vec::is_empty){return Err(unknown())}
                        initialized=true;
                    }
                    Some("stream_event") if initialized && frame["event"]["delta"]["type"]=="text_delta"=>{
                        if text.len()<65536 && let Some(s)=frame["event"]["delta"]["text"].as_str(){
                            text.push_str(s);turn.update(&text)?;
                        }
                    }
                    Some("result")=>{
                        if !initialized || frame["session_id"]!=target.native || frame["is_error"]!=false || frame["subtype"]!="success" {
                            return Err(route_error("Claude Code 未完成回复，请在官方客户端检查账号、原会话和模型"))
                        }
                        let answer=frame["result"].as_str().filter(|v|!v.is_empty()).ok_or_else(unknown)?;
                        if !child.wait().await.map_err(|_|unknown())?.success(){return Err(unknown())}
                        let mut updated=target.clone(); updated.existing=true;
                        let history=stamp(&turn.bench,&updated)?;
                        if route.history==history || !route.identity.ends_with(&fingerprint(&turn.bench)?){return Err(unknown())}
                        turn.update(answer)?;
                        return Ok(history)
                    }
                    _=>{}
                }
            }
        }
    }
}
