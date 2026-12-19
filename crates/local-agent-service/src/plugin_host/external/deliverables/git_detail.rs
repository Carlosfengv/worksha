//! Interactive, host-only reads. Resolve IDs against the unpaged projection.
//! Neither paths, arbitrary revisions nor API endpoints come from the renderer.
use super::*;
use futures_util::{StreamExt, stream};
use local_agent_core::plugin::platform::{
    DeliverableGitDetail as Detail, DeliverableNodeKind as Kind, DeliverableReview as Review,
};
use serde::Deserialize;
use serde_json::Value;
use std::process::Stdio;
use tokio::io::AsyncReadExt;

#[cfg(test)]
#[path = "git_detail_tests.rs"]
mod tests;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(in crate::plugin_host::external::platform) struct Request {
    revision: String,
    #[serde(flatten)]
    action: Action,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
enum Action {
    Diff {
        id: String,
    },
    Reviews {
        id: String,
        remote: String,
        hashes: Vec<String>,
    },
}

pub(in crate::plugin_host::external::platform) enum Job {
    Patch(Detail),
    Reviews(String, Vec<String>),
}

impl Reader<'_> {
    pub(in crate::plugin_host::external::platform) fn git_job(
        &self,
        request: Request,
        snapshot: &DeliverablesSnapshot,
    ) -> Result<Job> {
        self.ensure()?;
        if request.revision != self.revision {
            return Err(fail("grant_revoked"));
        }
        let grant = directory::load(
            self.db,
            self.plugin,
            self.selection,
            DirectoryPurpose::DeliverableProject,
        )?
        .ok_or(fail("permission_denied"))?;
        let project = ProjectDir {
            root: Path::new(&grant.path),
            handle: grant.open()?,
        };
        resolve(request.action, snapshot, &project)
    }
}

fn resolve(
    action: Action,
    snapshot: &DeliverablesSnapshot,
    project: &ProjectDir<'_>,
) -> Result<Job> {
    let rows = snapshot.nodes.as_deref().ok_or(fail("invalid_input"))?;
    let get = |id: &str| {
        rows.iter()
            .find(|n| n.id == id)
            .ok_or(fail("stale_snapshot"))
    };
    match action {
        Action::Reviews { id, remote, hashes } => {
            let repo = get(&id)?.git.as_ref().ok_or(fail("invalid_input"))?;
            if hashes.is_empty()
                || repo.remote.as_deref() != Some(&remote)
                || !repo.commits.iter().map(|c| &c.hash).eq(hashes.iter())
            {
                return Err(fail("stale_snapshot"));
            }
            let dir = project
                .git_dir(Path::new(&repo.root_path))
                .checked("permission_denied")?;
            if projects::git::deliverable_origin(&dir).as_deref() != Some(&remote) {
                return Err(fail("stale_snapshot"));
            }
            Ok(Job::Reviews(remote, hashes))
        }
        Action::Diff { id } => {
            let node = get(&id)?;
            let file = node.file.as_ref().ok_or(fail("invalid_input"))?;
            let root = Path::new(file.repo_root.as_deref().ok_or(fail("invalid_input"))?);
            let path = Path::new(&file.path);
            let rel = path
                .strip_prefix(root)
                .ok()
                .and_then(Path::to_str)
                .ok_or(fail("invalid_input"))?;
            if !permitted(path, Some(project)) || file.relative_path.as_deref() != Some(rel) {
                return Err(fail("permission_denied"));
            }
            let repo = rows
                .iter()
                .find(|n| n.kind == Kind::Repository && Path::new(&n.path) == root)
                .and_then(|n| n.git.as_ref())
                .ok_or(fail("stale_snapshot"))?;
            if let Some(hash) = &node.commit_hash {
                if !repo
                    .commits
                    .iter()
                    .any(|c| &c.hash == hash && c.files.iter().any(|p| p == rel))
                {
                    return Err(fail("stale_snapshot"));
                }
            } else if file.git_status.as_deref().is_none_or(|s| s == "??") {
                return Err(fail("invalid_input"));
            }
            let dir = project.git_dir(root).checked("permission_denied")?;
            let mut detail = Detail::default();
            match projects::git::deliverable_patch(&dir, rel, node.commit_hash.as_deref()) {
                Ok(body) => detail.diff = Some(body),
                Err(message) => detail.notice = Some(message),
            }
            Ok(Job::Patch(detail))
        }
    }
}

impl Job {
    pub(in crate::plugin_host::external::platform) async fn execute(self) -> Detail {
        match self {
            Self::Patch(detail) => detail,
            Self::Reviews(remote, hashes) => reviews(&remote, &hashes).await,
        }
    }
}

fn endpoint(remote: &str, hash: &str) -> Option<(&'static str, String)> {
    let (host, project) = remote.split_once('/')?;
    match host {
        "github.com" => Some((
            "github.com",
            format!("repos/{project}/commits/{hash}/pulls"),
        )),
        "gitlab.com" => Some((
            "gitlab.com",
            format!(
                "projects/{}/repository/commits/{hash}/merge_requests",
                project.replace('/', "%2F")
            ),
        )),
        _ => None,
    }
}

const MAX_RESPONSE: u64 = 1024 * 1024;

// Use the existing CLI account when installed. Only an explicit native
// confirmation authorizes this request. No token is extracted or stored.
async fn fetch(client: &reqwest::Client, remote: &str, hash: &str) -> Option<Vec<Value>> {
    let (host, path) = endpoint(remote, hash)?;
    let github = host == "github.com";
    let binary = if github { "gh" } else { "glab" };
    let cli = ["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin"]
        .into_iter()
        .map(|bin| Path::new(bin).join(binary))
        .find(|p| p.is_file());
    let mut bytes = Vec::new();
    if let Some(cli) = cli {
        let mut child = tokio::process::Command::new(cli)
            .current_dir("/")
            .env_clear()
            .env("HOME", dirs::home_dir()?)
            .env("PATH", "/usr/bin:/bin:/usr/local/bin:/opt/homebrew/bin")
            .env("GH_PROMPT_DISABLED", "1")
            .env("GH_NO_UPDATE_NOTIFIER", "1")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("NO_COLOR", "1")
            .args(["api", "--hostname", host, "--method", "GET", &path])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .stdout(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .ok()?;
        child
            .stdout
            .take()?
            .take(MAX_RESPONSE + 1)
            .read_to_end(&mut bytes)
            .await
            .ok()?;
        if bytes.len() as u64 > MAX_RESPONSE || !child.wait().await.ok()?.success() {
            return None;
        }
    } else {
        let base = if github {
            "https://api.github.com"
        } else {
            "https://gitlab.com/api/v4"
        };
        let mut response = client.get(format!("{base}/{path}")).send().await.ok()?;
        if !response.status().is_success() {
            return None;
        }
        while let Some(chunk) = response.chunk().await.ok()? {
            if (bytes.len() + chunk.len()) as u64 > MAX_RESPONSE {
                return None;
            }
            bytes.extend_from_slice(&chunk);
        }
    }
    serde_json::from_slice(&bytes).ok()
}

fn review(remote: &str, item: &Value) -> Option<Review> {
    let github = remote.starts_with("github.com/");
    let number = item[if github { "number" } else { "iid" }].as_u64()?;
    let route = if github { "pull" } else { "-/merge_requests" };
    let url = format!("https://{remote}/{route}/{number}");
    if !item[if github { "html_url" } else { "web_url" }]
        .as_str()?
        .eq_ignore_ascii_case(&url)
    {
        return None;
    }
    let value = |key: &str, limit: usize| {
        item.pointer(key)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .chars()
            .filter(|c| !c.is_control() || *c == '\n')
            .take(limit)
            .collect::<String>()
    };
    let state = match item["state"].as_str()? {
        _ if item["merged_at"].is_string() => "merged",
        "merged" => "merged",
        "closed" => "closed",
        "open" | "opened" if item["draft"].as_bool() == Some(true) => "draft",
        "open" | "opened" => "open",
        _ => "unknown",
    };
    Some(Review {
        number,
        url,
        state: state.into(),
        title: value("/title", 240),
        description: value(if github { "/body" } else { "/description" }, 3000),
        source_branch: value(
            if github {
                "/head/ref"
            } else {
                "/source_branch"
            },
            200,
        ),
        target_branch: value(
            if github {
                "/base/ref"
            } else {
                "/target_branch"
            },
            200,
        ),
        commits: Vec::new(),
    })
}

fn combine(remote: &str, results: Vec<(String, Option<Vec<Value>>)>, total: usize) -> Detail {
    let mut groups = BTreeMap::<u64, Review>::new();
    let mut verified = 0;
    let mut candidates = Vec::new();
    for (hash, result) in results {
        let Some(items) = result else {
            continue;
        };
        if items.is_empty() {
            verified += 1;
            continue;
        }
        // Ambiguous many-to-many associations stay as individual commits.
        let mut valid = BTreeMap::new();
        for item in &items {
            if let Some(r) = review(remote, item) {
                valid.entry(r.number).or_insert(r);
            }
        }
        if valid.len() > 1 && candidates.len() < 5 {
            let prefix = if remote.starts_with("github.com/") {
                "PR #"
            } else {
                "MR !"
            };
            let links = valid
                .keys()
                .take(5)
                .map(|n| format!("{prefix}{n}"))
                .collect::<Vec<_>>()
                .join("、");
            candidates.push(format!(
                "{} 的候选关联为 {links}",
                hash.chars().take(8).collect::<String>()
            ));
        }
        if valid.len() != 1 || items.len() != 1 {
            continue;
        }
        if let Some((_, r)) = valid.pop_first() {
            verified += 1;
            groups.entry(r.number).or_insert(r).commits.push(hash);
        }
    }
    let notice = if verified < total {
        Some(format!(
            "已核对 {verified}/{total} 个提交。其余提交查询失败或关联不唯一，保留单独展示。{}",
            candidates.join("。")
        ))
    } else if groups.is_empty() {
        Some("本次查询没有找到关联的合并请求。".into())
    } else {
        None
    };
    Detail {
        reviews: groups.into_values().collect(),
        notice,
        diff: None,
    }
}

async fn reviews(remote: &str, hashes: &[String]) -> Detail {
    let Ok(client) = reqwest::Client::builder()
        .user_agent("Worksha")
        .redirect(reqwest::redirect::Policy::none())
        .build()
    else {
        return combine(remote, vec![], hashes.len());
    };
    let client = &client;
    let mut pending = stream::iter(hashes.to_vec())
        .map(|hash| async move {
            let result = tokio::time::timeout(Duration::from_secs(5), fetch(client, remote, &hash))
                .await
                .ok()
                .flatten();
            (hash, result)
        })
        .buffer_unordered(3);
    let mut results = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(15), async {
        while let Some(row) = pending.next().await {
            results.push(row);
        }
    })
    .await;
    combine(remote, results, hashes.len())
}
