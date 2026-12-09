use std::{
    collections::{HashMap, HashSet},
    path::Path,
    process::Stdio,
    time::Duration,
};
use tokio::io::AsyncReadExt;

const UNKNOWN: &str = "无法确认相关进程归属，尚未退出或修改 Agent。请重新检查。";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct HermesProcesses {
    pub pids: Vec<u32>,
    pub gateway_running: bool,
}

fn is_python_executable(base: &str) -> bool {
    let lower = base.to_ascii_lowercase();
    lower == "python"
        || lower == "python3"
        || lower
            .strip_prefix("python3.")
            .is_some_and(|rest| !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit()))
}

async fn run_ps(fields: &str) -> Result<String, String> {
    let mut child = tokio::process::Command::new("/bin/ps")
        .args([
            "-ww",
            "-U",
            &local_agent_core::providers::current_uid().to_string(),
            "-o",
            fields,
        ])
        .current_dir("/")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|_| UNKNOWN.to_string())?;
    let stdout = child.stdout.take().ok_or(UNKNOWN)?;
    tokio::time::timeout(Duration::from_secs(2), async {
        let mut bytes = Vec::new();
        stdout
            .take(512 * 1024 + 1)
            .read_to_end(&mut bytes)
            .await
            .map_err(|_| UNKNOWN)?;
        if bytes.len() > 512 * 1024 || !child.wait().await.map_err(|_| UNKNOWN)?.success() {
            return Err(UNKNOWN.to_string());
        }
        String::from_utf8(bytes).map_err(|_| UNKNOWN.to_string())
    })
    .await
    .map_err(|_| UNKNOWN.to_string())?
}

// Only PID / parent PID / executable names are read; never arguments or environment.
pub(super) async fn read(agent: &str, roots: &[u32]) -> Result<(usize, usize), String> {
    let text = run_ps("pid=,ppid=,stat=,comm=").await?;
    classify(agent, &text, roots).map_err(str::to_string)
}

pub(super) async fn read_hermes() -> Result<HermesProcesses, String> {
    let comm = run_ps("pid=,ppid=,stat=,comm=").await?;
    let args = run_ps("pid=,args=").await?;
    classify_hermes(&comm, &args, std::process::id()).map_err(str::to_string)
}

fn classify_hermes(
    ps_comm: &str,
    ps_args: &str,
    self_pid: u32,
) -> Result<HermesProcesses, &'static str> {
    let mut commands = HashMap::new();
    for line in ps_args.lines().filter(|line| !line.trim().is_empty()) {
        if let Some((pid, cmd)) = line.trim().split_once(char::is_whitespace)
            && let Ok(pid) = pid.parse::<u32>()
        {
            commands.insert(pid, cmd.trim());
        }
    }
    let mut result = HermesProcesses::default();
    for line in ps_comm.lines().filter(|line| !line.trim().is_empty()) {
        let (pid, rest) = line.trim().split_once(char::is_whitespace).ok_or(UNKNOWN)?;
        let (parent, rest) = rest
            .trim_start()
            .split_once(char::is_whitespace)
            .ok_or(UNKNOWN)?;
        let pid = pid.parse::<u32>().map_err(|_| UNKNOWN)?;
        let parent = parent.parse::<u32>().map_err(|_| UNKNOWN)?;
        if pid == 0 || pid == self_pid || parent == self_pid {
            continue;
        }
        let (status, executable) = rest
            .trim_start()
            .split_once(char::is_whitespace)
            .unwrap_or((rest.trim(), ""));
        if status.starts_with('Z') {
            continue;
        }
        let base = Path::new(executable.trim())
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or(UNKNOWN)?;
        let cmd = commands.get(&pid).copied().unwrap_or("");
        let matched = if base == "hermes" {
            true
        } else if is_python_executable(base) {
            cmd.contains("/bin/hermes")
                || cmd.contains("hermes_cli")
                || cmd.contains("/hermes-agent/")
        } else {
            false
        };
        if matched {
            result.pids.push(pid);
            if cmd.split_whitespace().any(|tok| tok == "gateway")
                || cmd.contains("hermes_cli.gateway")
                || cmd.contains("/gateway/")
            {
                result.gateway_running = true;
            }
        }
    }
    Ok(result)
}

fn classify(agent: &str, text: &str, roots: &[u32]) -> Result<(usize, usize), &'static str> {
    let mut parents = HashMap::new();
    let mut matching = Vec::new();
    for line in text.lines().filter(|line| !line.trim().is_empty()) {
        let (pid, rest) = line.trim().split_once(char::is_whitespace).ok_or(UNKNOWN)?;
        let (parent, rest) = rest
            .trim_start()
            .split_once(char::is_whitespace)
            .ok_or(UNKNOWN)?;
        let pid = pid.parse::<u32>().map_err(|_| UNKNOWN)?;
        let parent = parent.parse::<u32>().map_err(|_| UNKNOWN)?;
        if pid == 0 || parents.insert(pid, parent).is_some() {
            return Err(UNKNOWN);
        }
        let (status, executable) = rest
            .trim_start()
            .split_once(char::is_whitespace)
            .unwrap_or((rest.trim(), ""));
        if status.starts_with('Z') {
            continue;
        }
        let base = Path::new(executable.trim())
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or(UNKNOWN)?;
        let relevant = match agent {
            "codex" => ["codex", "Codex", "ChatGPT"].contains(&base),
            "opencode" => ["opencode", "opencode-cli", "OpenCode"].contains(&base),
            "claude-desktop" => ["claude-desktop", "Claude"].contains(&base),
            _ => return Err(UNKNOWN),
        };
        if relevant {
            matching.push(pid);
        }
    }
    let owned = matching
        .iter()
        .filter(|pid| {
            let mut current = **pid;
            let mut seen = HashSet::new();
            while current > 1 && seen.insert(current) {
                if roots.contains(&current) {
                    return true;
                }
                let Some(parent) = parents.get(&current) else {
                    return false;
                };
                current = *parent;
            }
            false
        })
        .count();
    Ok((matching.len(), owned))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn opencode_embedded_cli_ownership_follows_desktop_ancestry() {
        let processes = "10 1 S /Applications/OpenCode.app/Contents/MacOS/OpenCode\n\
                         11 10 S /Users/test/Library/Application Support/ai.opencode.desktop/cli/2.2.7-arm64/opencode-cli\n\
                         12 11 S /test/opencode\n\
                         20 1 S /bin/zsh\n\
                         21 20 S /test/opencode-cli\n";
        assert_eq!(classify("opencode", processes, &[10]).unwrap(), (4, 3));
        assert_eq!(classify("opencode", processes, &[]).unwrap(), (4, 0));
        assert_eq!(
            classify("opencode", "11 1 S /test/opencode-cli", &[10]).unwrap(),
            (1, 0)
        );
    }
    #[test]
    fn desktop_helpers_are_owned_but_independent_terminal_clients_are_not() {
        let processes = "10 1 S /Applications/ChatGPT.app/Contents/MacOS/ChatGPT\n11 10 S /app/codex\n12 10 S /app/node_repl\n13 12 S /app/codex\n20 1 S /bin/zsh\n21 20 S /app/codex\n22 1 Z+ (codex)\n23 1 Z\n";
        assert_eq!(classify("codex", processes, &[10]).unwrap(), (4, 3));
        assert_eq!(classify("codex", processes, &[]).unwrap(), (4, 0));
        assert_eq!(
            classify(
                "opencode",
                "10 1 S /app/OpenCode\n11 10 S /app/opencode",
                &[10]
            )
            .unwrap(),
            (2, 2)
        );
        assert_eq!(
            classify(
                "claude-desktop",
                "10 1 S /app/Claude\n11 10 S /app/claude",
                &[10]
            )
            .unwrap(),
            (1, 1)
        );
    }
    #[test]
    fn malformed_missing_or_cyclic_ancestry_never_proves_desktop_ownership() {
        assert!(classify("codex", "broken", &[10]).is_err());
        assert!(classify("codex", "11 1 S codex\n11 10 S codex", &[10]).is_err());
        assert_eq!(
            classify("codex", "11 12 S codex\n12 11 S node", &[10]).unwrap(),
            (1, 0)
        );
        assert_eq!(classify("codex", "11 99 S codex", &[10]).unwrap(), (1, 0));
        assert!(classify("invalid", "11 1 S codex", &[10]).is_err());
    }
    #[test]
    fn hermes_classification_detects_cli_python_and_gateway_daemons() {
        let comm = "5522 1 S /Users/test/.hermes/hermes-agent/venv/bin/python3.11\n\
                    5530 100 S /Users/test/.hermes/bin/hermes\n\
                    5540 1 S /usr/bin/python3\n\
                    5550 1 Z /Users/test/.hermes/bin/hermes\n";
        let args = "5522 /Users/test/.hermes/hermes-agent/venv/bin/python3.11 /Users/test/.hermes/hermes-agent/venv/bin/hermes gateway run\n\
                    5530 hermes\n\
                    5540 python3 -m http.server\n\
                    5550 hermes\n";
        let found = classify_hermes(comm, args, 9999).unwrap();
        assert_eq!(found.pids, vec![5522, 5530]);
        assert!(found.gateway_running);

        let cli_only = classify_hermes(
            "5530 100 S /Users/test/.hermes/bin/hermes\n",
            "5530 hermes\n",
            9999,
        )
        .unwrap();
        assert_eq!(cli_only.pids, vec![5530]);
        assert!(!cli_only.gateway_running);
    }
}
