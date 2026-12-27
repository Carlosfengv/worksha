//! Product identity and supported entry points. A history grant never implies
//! permission to run a CLI or use a model-control socket.
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum History {
    Dsh,
    Antigravity,
}

impl History {
    pub(crate) fn package(self) -> &'static str {
        match self {
            Self::Dsh => "net.worksha.dsh-desktop",
            Self::Antigravity => "net.worksha.antigravity.source",
        }
    }
    pub(crate) fn root(self) -> &'static str {
        match self {
            Self::Dsh => ".dsh/sessions",
            Self::Antigravity => ".gemini",
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) enum Feed {
    Native(&'static str, u64),
    Cask(&'static str),
    Codex,
    AntigravityCli,
    Hermes,
}
use Feed::*;

pub(crate) mod antigravity;
pub(crate) mod bridge;
pub(crate) mod conversation;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Bridge {
    Antigravity,
}

pub(crate) struct Adapter {
    pub bridge: Option<Bridge>,
    pub id: &'static str,
    pub name: &'static str,
    pub cli: Option<&'static str>,
    pub applications: &'static [&'static str],
    pub bundled: &'static [&'static str],
    pub baseline: Option<&'static str>,
    pub history: Option<History>,
    pub config: bool,
    pub task_cli: bool,
    pub feeds: &'static [Feed],
}

pub(crate) const CODEX_BINARIES: &[&str] = &[
    "Contents/Resources/codex-cli/CodexCLI.app/Contents/MacOS/codex",
    "Contents/Resources/codex-cli/bin/codex",
    "Contents/Resources/codex",
];

pub(crate) const ADAPTERS: &[Adapter] = &[
    Adapter {
        id: "claude",
        bridge: None,
        feeds: &[Native("@anthropic-ai/claude-code", 2)],
        config: true,
        task_cli: true,
        name: "Claude Code",
        cli: Some("claude"),
        applications: &[],
        bundled: &[],
        baseline: Some("2.1.34"),
        history: None,
    },
    Adapter {
        id: "claude-desktop",
        bridge: None,
        feeds: &[Cask("claude")],
        config: true,
        task_cli: false,
        name: "Claude",
        cli: None,
        applications: &["Claude"],
        bundled: &[],
        baseline: None,
        history: None,
    },
    Adapter {
        id: "codex",
        bridge: None,
        feeds: &[Codex, Cask("codex-app")],
        config: true,
        task_cli: false,
        name: "Codex",
        cli: Some("codex"),
        applications: &["Codex", "ChatGPT"],
        bundled: CODEX_BINARIES,
        baseline: Some("0.166.0"),
        history: None,
    },
    Adapter {
        id: "opencode",
        bridge: None,
        feeds: &[
            Native("opencode", 1),
            Native("@opencode/cli", 2),
            Cask("opencode-desktop"),
        ],
        config: true,
        task_cli: true,
        name: "OpenCode",
        cli: Some("opencode"),
        applications: &["OpenCode"],
        bundled: &["Contents/Resources/opencode-cli"],
        baseline: Some("2.0.8"),
        history: None,
    },
    Adapter {
        id: "hermes",
        bridge: None,
        feeds: &[Hermes],
        config: true,
        task_cli: false,
        name: "Hermes Agent",
        cli: Some("hermes"),
        applications: &[],
        bundled: &[],
        baseline: None,
        history: None,
    },
    Adapter {
        id: "dsh",
        bridge: None,
        feeds: &[Cask("deepseek-harness")],
        config: false,
        task_cli: false,
        name: "DeepSeek Harness",
        cli: Some("dsh"),
        applications: &["DeepSeek Harness"],
        bundled: &["Contents/Resources/runtime/cli/bin/dsh"],
        baseline: None,
        history: Some(History::Dsh),
    },
    Adapter {
        id: "antigravity",
        bridge: Some(Bridge::Antigravity),
        feeds: &[Cask("antigravity"), AntigravityCli],
        config: false,
        task_cli: false,
        name: "Antigravity",
        cli: Some("agy"),
        applications: &["Antigravity"],
        bundled: &[],
        baseline: None,
        history: Some(History::Antigravity),
    },
    Adapter {
        id: "grok",
        bridge: None,
        feeds: &[Cask("grok-build")],
        config: false,
        task_cli: false,
        name: "Grok",
        cli: Some("grok"),
        applications: &[],
        bundled: &[],
        baseline: None,
        history: None,
    },
];

pub(crate) mod connection;

use local_agent_core::providers::{
    ConfigError,
    config::{self, NativeConfigAdapter},
};

/// Installation alone never enables writes. The mounted format must also agree.
pub(crate) fn native(id: &str) -> Result<&'static dyn NativeConfigAdapter, ConfigError> {
    if !ADAPTERS.iter().any(|a| a.config && a.id == id) {
        return Err(ConfigError::new(
            "unsupported",
            "此客户端没有可用的原生配置适配器",
        ));
    }
    config::builtin().resolve(id)
}
pub(crate) fn validate_directory() -> Result<(), &'static str> {
    let ids = native_ids();
    let products = local_agent_core::agents::builtin_directory().products();
    if ids.len() != config::builtin().ids().count()
        || ids.len() != ADAPTERS.iter().filter(|a| a.config).count()
    {
        return Err("原生配置与接入适配器不一致");
    }
    for id in ids {
        let adapter = native(id).map_err(|_| "原生适配器未装配")?;
        if !products.iter().any(|p| p.config_id == id)
            || !matches!(
                adapter.protocol(),
                Some("messages" | "chat-completions" | "responses")
            )
            || adapter.supports_member() && adapter.protocol() != Some("messages")
        {
            return Err("接入配置缺少匹配的产品或协议");
        }
    }
    Ok(())
}
pub(crate) fn native_ids() -> Vec<&'static str> {
    config::builtin()
        .ids()
        .filter(|id| native(id).is_ok())
        .collect()
}

/// Native protocols come from the same descriptor as configuration generation.
/// Only the already authorized plugin bridge supports the Messages fallback.
pub(crate) fn protocol(id: &str) -> &'static str {
    match id {
        crate::grok::PRODUCT | local_agent_core::routing::chat::AGENT => "chat-completions",
        _ => native(id)
            .ok()
            .and_then(|a| a.protocol())
            .unwrap_or("messages"),
    }
}
