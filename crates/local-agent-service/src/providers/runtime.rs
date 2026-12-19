use super::{
    installation::{self, Compatibility},
    process::{self, output},
};
use crate::AppState;
use local_agent_core::providers::{self, ConfigError};
use serde::Serialize;
use std::path::{Path as FilePath, PathBuf};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Runtime {
    pub(super) agent_id: String,
    pub(super) version: Option<String>,
    pub(super) desktop_version: Option<String>,
    pub(super) baseline: Option<&'static str>,
    pub(super) below_baseline: Option<bool>,
    pub(super) supported: bool,
    pub(super) processes: Option<usize>,
    pub(super) reason: String,
}

pub(crate) fn binary(agent: &str) -> Option<PathBuf> {
    installation::binary(agent)
}

fn fixture_version(agent: &str) -> Option<&'static str> {
    #[cfg(debug_assertions)]
    if std::env::var("LOCAL_AGENT_TEST_MEMORY_VAULT").as_deref() == Ok("1")
        && std::env::var("LOCAL_AGENT_TEST_IDLE_AGENTS").as_deref() == Ok("1")
    {
        return match agent {
            "claude" => Some("2.1.286"),
            "codex" => Some("0.163.0"),
            "opencode" => Some("1.18.15"),
            "claude-desktop" => Some("2.2553.1"),
            "hermes" => Some("2026.4.8"),
            _ => None,
        };
    }
    let _ = agent;
    None
}

fn compatibility(agent: &str) -> Compatibility {
    if let Some(version) = fixture_version(agent) {
        return Compatibility {
            version: Some(version.into()),
            result: Ok(()),
        };
    }
    installation::compatibility(agent)
}

pub(super) fn runtimes() -> Vec<Runtime> {
    let fixture = fixture_version("claude").is_some();
    let snapshot = if fixture {
        Some(ProcessSnapshot::default())
    } else {
        process_snapshot(true, true)
    };
    crate::agent_adapters::ADAPTERS
        .iter()
        .filter(|a| a.config)
        .map(|adapter| {
            let agent = adapter.id;
            let Compatibility { version, result } = compatibility(agent);
            let baseline = installation::inventory::baseline(agent, version.as_deref());
            Runtime {
                desktop_version: if fixture || adapter.cli.is_none() {
                    None
                } else {
                    installation::desktop_version(adapter)
                },
                baseline: baseline.map(|v| v.0),
                below_baseline: baseline.map(|v| v.1),
                agent_id: agent.into(),
                version,
                supported: result.is_ok(),
                processes: snapshot
                    .as_ref()
                    .and_then(|snapshot| snapshot.count(agent))
                    .map(ProcessCount::total),
                reason: if fixture {
                    "隔离临时目录测试进程状态".into()
                } else {
                    result.err().map_or_else(String::new, |error| error.message)
                },
            }
        })
        .collect()
}

pub(crate) fn supported_version(agent: &str) -> Result<Option<String>, ConfigError> {
    crate::agent_adapters::native(agent)?;
    let Compatibility { version, result } = compatibility(agent);
    result.map(|()| version)
}
pub(crate) fn require_supported(agent: &str) -> Result<(), ConfigError> {
    supported_version(agent).map(|_| ())
}

#[derive(Default)]
struct ProcessSnapshot {
    processes: String,
    node_commands: Option<String>,
    python_commands: Option<String>,
    probes: std::collections::HashSet<u32>,
}

#[derive(Default, Debug, PartialEq, Eq)]
struct ProcessCount {
    desktop: usize,
    other: usize,
    desktop_pids: Vec<u32>,
    other_pids: Vec<u32>,
}

impl ProcessCount {
    fn total(self) -> usize {
        self.desktop + self.other
    }
}

fn format_pids(pids: &[u32]) -> String {
    const LIMIT: usize = 5;
    let shown: Vec<String> = pids.iter().take(LIMIT).map(u32::to_string).collect();
    if pids.len() > LIMIT {
        format!("PID {} 等 {} 个", shown.join("、"), pids.len())
    } else {
        format!("PID {}", shown.join("、"))
    }
}

fn process_row(line: &str) -> Option<(u32, u32, &str, &str)> {
    let (pid, rest) = line.trim_start().split_once(char::is_whitespace)?;
    let (parent, rest) = rest.trim_start().split_once(char::is_whitespace)?;
    let (status, executable) = rest
        .trim_start()
        .split_once(char::is_whitespace)
        .unwrap_or((rest.trim(), ""));
    Some((
        pid.parse().ok()?,
        parent.parse().ok()?,
        status,
        executable.trim(),
    ))
}

fn is_python_executable(base: &str) -> bool {
    matches!(base, "python" | "python3" | "Python") || base.starts_with("python3.")
}

fn process_snapshot(
    need_node_commands: bool,
    need_python_commands: bool,
) -> Option<ProcessSnapshot> {
    let uid = providers::current_uid().to_string();
    let mut probes = process::version_probes()?;
    let processes = output(
        FilePath::new("/bin/ps"),
        &["-ww", "-U", &uid, "-o", "pid=,ppid=,stat=,comm="],
    )?;
    probes.extend(process::version_probes()?);
    let mut snapshot = ProcessSnapshot {
        processes,
        probes,
        ..Default::default()
    };
    if need_node_commands {
        let node_pids = snapshot
            .processes
            .lines()
            .filter_map(process_row)
            .filter(|(_, _, status, name)| {
                !status.starts_with('Z')
                    && FilePath::new(name)
                        .file_name()
                        .is_some_and(|base| base == "node")
            })
            .map(|(pid, _, _, _)| pid.to_string())
            .collect::<Vec<_>>()
            .join(",");
        if !node_pids.is_empty() {
            snapshot.node_commands = output(
                FilePath::new("/bin/ps"),
                &["-ww", "-p", &node_pids, "-o", "pid=,args="],
            );
        }
    }
    if need_python_commands {
        let python_pids = snapshot
            .processes
            .lines()
            .filter_map(process_row)
            .filter(|(_, _, status, name)| {
                !status.starts_with('Z')
                    && FilePath::new(name)
                        .file_name()
                        .and_then(|base| base.to_str())
                        .is_some_and(is_python_executable)
            })
            .map(|(pid, _, _, _)| pid.to_string())
            .collect::<Vec<_>>()
            .join(",");
        if !python_pids.is_empty() {
            snapshot.python_commands = output(
                FilePath::new("/bin/ps"),
                &["-ww", "-p", &python_pids, "-o", "pid=,args="],
            );
        }
    }
    Some(snapshot)
}

/// Match only absolute executable names, never command arguments. A match
/// identifies a launch path, not the in-memory version of the process.
pub(super) fn executable_paths() -> Option<Vec<PathBuf>> {
    if fixture_version("claude").is_some() {
        return None;
    }
    let snapshot = process_snapshot(false, false)?;
    Some(
        snapshot
            .processes
            .lines()
            .filter_map(process_row)
            .filter(|(pid, _, status, name)| {
                !status.starts_with('Z')
                    && !snapshot.probes.contains(pid)
                    && FilePath::new(name).is_absolute()
            })
            .map(|(_, _, _, name)| PathBuf::from(name))
            .collect(),
    )
}

impl ProcessSnapshot {
    fn count(&self, agent: &str) -> Option<ProcessCount> {
        let mut count = ProcessCount::default();
        for line in self
            .processes
            .lines()
            .filter(|line| !line.trim().is_empty())
        {
            let (pid, parent, status, executable) = process_row(line)?;
            if status.starts_with('Z')
                || (parent == std::process::id() && self.probes.contains(&pid))
            {
                continue;
            }
            let base = FilePath::new(executable).file_name()?.to_str()?;
            if (agent == "codex" && ["Codex", "ChatGPT"].contains(&base))
                || (agent == "opencode" && base == "OpenCode")
                || (agent == "claude-desktop" && base == "Claude")
            {
                count.desktop += 1;
                count.desktop_pids.push(pid);
            } else if base == agent
                || (agent == "opencode" && base == "opencode-cli")
                || (agent == "claude" && executable.contains("/claude/versions/"))
            {
                count.other += 1;
                count.other_pids.push(pid);
            } else if agent == "claude" && base == "node" {
                // Never return or persist command lines.
                let command = self.node_commands.as_deref()?.lines().find_map(|line| {
                    let (id, args) = line.trim().split_once(char::is_whitespace)?;
                    (id.parse::<u32>().ok()? == pid).then_some(args.trim())
                })?;
                if command.is_empty() {
                    return None;
                }
                if command.contains("@anthropic-ai/claude-code/")
                    || command.contains("/claude-code/cli.js")
                {
                    count.other += 1;
                    count.other_pids.push(pid);
                }
            } else if agent == "hermes" && is_python_executable(base) {
                let command = self.python_commands.as_deref()?.lines().find_map(|line| {
                    let (id, args) = line.trim().split_once(char::is_whitespace)?;
                    (id.parse::<u32>().ok()? == pid).then_some(args.trim())
                })?;
                if command.is_empty() {
                    return None;
                }
                if command.contains("/bin/hermes")
                    || command.contains("hermes_cli")
                    || command.contains("/hermes-agent/")
                {
                    count.other += 1;
                    count.other_pids.push(pid);
                }
            }
        }
        Some(count)
    }
}

pub(crate) fn check_idle(state: &AppState, agent: &str) -> Result<(), ConfigError> {
    let count = if fixture_version(agent).is_some() {
        ProcessCount::default()
    } else {
        process_snapshot(agent == "claude", agent == "hermes")
            .and_then(|snapshot| snapshot.count(agent))
            .ok_or_else(|| {
                ConfigError::new(
                    "agent_busy",
                    "暂时无法确认 Agent 进程状态，尚未写入。请稍后重试，原预览与加密备份仍保留。",
                )
            })?
    };
    let message = match (agent, count.desktop, count.other) {
        (_, 0, 0) => None,
        ("codex", desktop, 0) => Some(format!(
            "仍检测到 {desktop} 个 Codex／ChatGPT 桌面进程（{}），尚未写入。请在相关 App 中按 ⌘Q 完全退出后重试。",
            format_pids(&count.desktop_pids)
        )),
        ("codex", 0, other) => Some(format!(
            "仍检测到 {other} 个 Codex CLI 或后台进程（{}），尚未写入。请在原终端或所属应用中正常结束相关任务后重试。",
            format_pids(&count.other_pids)
        )),
        ("codex", desktop, other) => Some(format!(
            "仍检测到 {desktop} 个 Codex／ChatGPT 桌面进程（{}）和 {other} 个 Codex CLI 或后台进程（{}），尚未写入。请退出相关应用和终端任务后重试。",
            format_pids(&count.desktop_pids),
            format_pids(&count.other_pids)
        )),
        ("opencode", desktop, 0) => Some(format!(
            "仍检测到 {desktop} 个 OpenCode 桌面进程（{}），尚未写入。请在 OpenCode 应用中按 ⌘Q 完全退出后重试。",
            format_pids(&count.desktop_pids)
        )),
        ("opencode", 0, other) => Some(format!(
            "仍检测到 {other} 个 OpenCode CLI 或后台进程（{}），尚未写入。请在原终端退出（或结束对应进程）后重试。",
            format_pids(&count.other_pids)
        )),
        ("opencode", desktop, other) => Some(format!(
            "仍检测到 {desktop} 个 OpenCode 桌面进程（{}）和 {other} 个 OpenCode CLI 或后台进程（{}），尚未写入。请退出 OpenCode 应用和终端任务后重试。",
            format_pids(&count.desktop_pids),
            format_pids(&count.other_pids)
        )),
        ("claude-desktop", desktop, _) => Some(format!(
            "仍检测到 {desktop} 个 Claude 桌面进程（{}），尚未写入。请在 Claude 应用中按 ⌘Q 完全退出后重试。",
            format_pids(&count.desktop_pids)
        )),
        ("claude", _, other) => Some(format!(
            "仍检测到 {other} 个 Claude Code 进程（{}），尚未写入。请在原终端退出 Claude Code 后重试。",
            format_pids(&count.other_pids)
        )),
        ("hermes", _, other) => Some(format!(
            "仍检测到 {other} 个 Hermes Agent 进程（{}），尚未写入。请在原终端退出 Hermes Agent 后重试。",
            format_pids(&count.other_pids)
        )),
        _ => Some("Agent 仍在运行，尚未写入。请正常退出相关客户端后重试。".into()),
    };
    if let Some(message) = message {
        return Err(ConfigError::new("agent_busy", &message));
    }
    let observed_agent = if agent == "claude-desktop" {
        "claude"
    } else {
        agent
    };
    if state.observation.active_count(observed_agent) != 0 {
        return Err(ConfigError::new(
            "agent_busy",
            "本机网关仍有此 Agent 的请求未结束，尚未写入。请等待请求结束后重试。",
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn opencode_embedded_cli_processes_are_counted_until_they_exit() {
        let parent = std::process::id();
        let mut snapshot = ProcessSnapshot {
            processes: format!(
                "10 1 S /Applications/OpenCode.app/Contents/MacOS/OpenCode\n\
                 11 10 S /Users/test/Library/Application Support/ai.opencode.desktop/cli/2.2.7-arm64/opencode-cli\n\
                 20 1 S /bin/zsh\n\
                 21 20 S /test/opencode-cli\n\
                 22 20 S /test/opencode\n\
                 30 1 Z /test/opencode-cli\n\
                 31 {parent} S /test/opencode-cli\n"
            ),
            probes: [31].into(),
            ..Default::default()
        };
        assert_eq!(
            snapshot.count("opencode"),
            Some(ProcessCount {
                desktop: 1,
                other: 3,
                desktop_pids: vec![10],
                other_pids: vec![11, 21, 22],
            })
        );
        assert_eq!(format_pids(&[11, 21, 22]), "PID 11、21、22");
        assert_eq!(
            format_pids(&[1, 2, 3, 4, 5, 6]),
            "PID 1、2、3、4、5 等 6 个"
        );
        snapshot.processes = "11 1 S /test/opencode-cli\n".into();
        assert_eq!(snapshot.count("opencode").map(ProcessCount::total), Some(1));
        snapshot.processes =
            format!("30 1 Z /test/opencode-cli\n31 {parent} S /test/opencode-cli\n");
        assert_eq!(snapshot.count("opencode").map(ProcessCount::total), Some(0));
    }
    #[test]
    fn exited_and_owned_version_processes_do_not_block_codex() {
        let parent = std::process::id();
        let mut snapshot = ProcessSnapshot {
            processes: format!(
                "10 1 Z+ (Codex)\n11 1 Z\n12 {parent} S /app/codex\n13 1 S /Applications/ChatGPT.app/Contents/MacOS/ChatGPT\n14 1 S /app/codex\n15 1 S /Applications/Codex.app/Contents/MacOS/Codex\n"
            ),
            probes: [12, 14].into(),
            ..Default::default()
        };
        assert_eq!(
            snapshot.count("codex"),
            Some(ProcessCount {
                desktop: 2,
                other: 1,
                desktop_pids: vec![13, 15],
                other_pids: vec![14],
            })
        );
        snapshot.processes = format!("10 1 Z+ (Codex)\n11 1 Z\n12 {parent} S /app/codex\n");
        assert_eq!(snapshot.count("codex").map(ProcessCount::total), Some(0));
        snapshot.processes.push_str("broken\n");
        assert_eq!(snapshot.count("codex"), None);
    }
    #[test]
    fn only_claude_hosts_count_and_unreadable_nodes_remain_unknown() {
        let mut snapshot = ProcessSnapshot {
            processes: "10 1 S /usr/bin/node\n11 1 S /Users/test/.local/share/claude/versions/2.1.286\n12 1 S /usr/bin/node\n13 1 S /app/codex\n14 1 S /app/claude\n".into(),
            node_commands: Some("10 node /project/node_modules/vite/bin/vite.js\n12 node /npm/@anthropic-ai/claude-code/cli.js\n".into()),
            ..Default::default()
        };
        assert_eq!(snapshot.count("claude").map(ProcessCount::total), Some(3));
        assert_eq!(snapshot.count("codex").map(ProcessCount::total), Some(1));
        snapshot.node_commands = None;
        assert_eq!(snapshot.count("claude"), None);
        snapshot.node_commands = Some("10 node app.js".into());
        assert_eq!(snapshot.count("claude"), None);
        snapshot.processes = "10 1 S /usr/bin/node".into();
        assert_eq!(snapshot.count("claude").map(ProcessCount::total), Some(0));
    }

    #[test]
    fn counts_hermes_binary_and_python_cli_without_counting_unrelated_python() {
        let snapshot = ProcessSnapshot {
            processes: "10 1 S /usr/bin/python3\n11 1 S /Users/test/.hermes/hermes-agent/venv/bin/python3\n12 1 S /Users/test/.local/bin/hermes\n".into(),
            python_commands: Some(
                "10 python3 /project/server.py\n11 python3 /Users/test/.hermes/hermes-agent/venv/bin/hermes chat\n"
                    .into(),
            ),
            ..Default::default()
        };
        assert_eq!(snapshot.count("hermes").map(ProcessCount::total), Some(2));
    }
}
