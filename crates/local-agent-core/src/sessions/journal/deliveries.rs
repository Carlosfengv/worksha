//! Local pointers from final replies and confirmed push receipts. No filesystem
//! or network access, including when reading a historical note.
use super::time;
use crate::projects::git::public_origin;
use chrono::{DateTime, Utc};
use std::{
    collections::BTreeSet,
    path::{Component, Path, PathBuf},
};

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, serde::Serialize, serde::Deserialize)]
pub enum DeliveryTarget {
    File(PathBuf),
    Commit(String),
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct SessionDelivery {
    pub reply: Option<String>,
    pub(in crate::sessions) final_reply: bool,
    pub export_call: Option<String>,
    pub at: DateTime<Utc>,
    pub target: DeliveryTarget,
}

fn hash(value: &str) -> bool {
    (7..=40).contains(&value.len()) && value.bytes().all(|c| c.is_ascii_hexdigit())
}

fn commit(origin: &str, sha: &str) -> Option<String> {
    let repo = public_origin(origin)?;
    let prefix = if repo.starts_with("gitlab.com/") {
        "/-"
    } else {
        ""
    };
    hash(sha).then(|| format!("https://{repo}{prefix}/commit/{sha}"))
}

pub fn is_commit_url(raw: &str) -> bool {
    let Some((repo, sha)) = raw.rsplit_once("/commit/") else {
        return false;
    };
    commit(repo.strip_suffix("/-").unwrap_or(repo), sha).as_deref() == Some(raw)
}

fn file(raw: &str, cwd: Option<&str>) -> Option<PathBuf> {
    let raw = raw
        .strip_prefix("file://")
        .filter(|p| p.starts_with('/'))
        .unwrap_or(raw);
    if raw.len() > 2048 || raw.contains(['?', '#', ':', '\\']) || raw.starts_with("//") {
        return None;
    }
    // Decode a path, not a URL. Never normalize away parent components.
    let mut bytes = Vec::with_capacity(raw.len());
    let mut iter = raw.bytes();
    while let Some(b) = iter.next() {
        bytes.push(if b == b'%' {
            let n =
                u8::from_str_radix(std::str::from_utf8(&[iter.next()?, iter.next()?]).ok()?, 16)
                    .ok()?;
            if matches!(n, b'/' | b'\\' | b':') {
                return None;
            }
            n
        } else {
            b
        });
    }
    let path = PathBuf::from(String::from_utf8(bytes).ok()?);
    let path = if path.is_absolute() {
        path
    } else {
        Path::new(cwd?).join(path)
    };
    let relative = cwd.and_then(|p| path.strip_prefix(p).ok()).unwrap_or(&path);
    if !path.is_absolute()
        || path.components().any(|c| c == Component::ParentDir)
        || relative.components().any(|c| match c {
            Component::RootDir => false,
            Component::Normal(n) => {
                let s = n.to_string_lossy();
                (s.starts_with('.') && s != ".codex")
                    || s.chars().any(|c| {
                        c.is_control()
                            || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
                    })
            }
            _ => true,
        })
    {
        return None;
    }
    if let Some((_, rest)) = path.to_str()?.split_once("/.codex/")
        && !rest.starts_with("visualizations/")
    {
        return None;
    }
    let name = path.file_name()?.to_str()?.to_lowercase();
    if name.starts_with("codex-clipboard-")
        || matches!(
            name.as_str(),
            "agents.md" | "claude.md" | "readme.md" | "changelog.md"
        )
    {
        return None;
    }
    matches!(
        path.extension()?.to_str()?.to_ascii_lowercase().as_str(),
        "html"
            | "htm"
            | "pdf"
            | "md"
            | "txt"
            | "rtf"
            | "doc"
            | "docx"
            | "pptx"
            | "xlsx"
            | "csv"
            | "numbers"
            | "pages"
            | "zip"
            | "dmg"
            | "pkg"
            | "laplug"
            | "3mf"
            | "stl"
            | "step"
            | "svg"
            | "mp4"
            | "mov"
            | "mp3"
            | "wav"
            | "webm"
    )
    .then_some(path)
}

fn commit_subject<'a>(line: &'a str, raw: &str) -> Option<&'a str> {
    let (first, subject) = line.strip_prefix('|')?.split_once('|')?;
    let (label, url) = first.trim().strip_prefix('[')?.split_once("](")?;
    (url.strip_suffix(')')? == raw && hash(label) && raw.rsplit('/').next()?.starts_with(label))
        .then(|| subject.trim())
}

#[derive(Clone, Default)]
pub(in crate::sessions) struct Deliveries {
    pub(super) reply: Option<String>,
    shown: Vec<SessionDelivery>,
    inputs: BTreeSet<DeliveryTarget>,
    pushes: BTreeSet<String>,
}

impl Deliveries {
    fn add(&mut self, at: DateTime<Utc>, target: DeliveryTarget) {
        if self.shown.len() == 64 {
            self.shown.remove(0);
        }
        self.shown.push(SessionDelivery {
            at,
            target,
            reply: self.reply.clone(),
            final_reply: false,
            export_call: None,
        });
    }

    pub(super) fn link(
        &mut self,
        stamp: Option<&str>,
        raw: &str,
        cwd: Option<&str>,
        user: bool,
        context: &str,
    ) {
        let target = if raw.starts_with("https://") {
            if !is_commit_url(raw) {
                return;
            }
            DeliveryTarget::Commit(raw.to_owned())
        } else if let Some(path) = file(raw, cwd) {
            DeliveryTarget::File(path)
        } else {
            return;
        };
        if user {
            if self.inputs.len() < 64 {
                self.inputs.insert(target);
            }
        } else if let Some(at) = time(stamp) {
            // A footer can put an old backup and today's build on the same
            // line. Treat separate Markdown links independently only when the
            // whole line is a list of links, keeping any prose qualifiers.
            let mut context = context.trim();
            if context.contains(" · ")
                && context.split(" · ").all(|part| {
                    let p = part.trim();
                    p.starts_with('[') && p.ends_with(')') && p.matches("](").count() == 1
                })
                && let Some(part) = context.split(" · ").find(|part| part.contains(raw))
            {
                context = part;
            }
            // In a commit table “documentation and examples” can be the
            // actual change. Require a linked matching SHA in the first cell.
            // Keep rejecting illustrative links, failures and drafts.
            let change_row = matches!(target, DeliveryTarget::Commit(_))
                && commit_subject(context, raw).is_some_and(|s| !s.starts_with("示例"));
            let context = context.to_lowercase();
            if (!change_row && context.contains("示例"))
                || [
                    "参考",
                    "草稿",
                    "原始文件",
                    "旧版",
                    "原文件",
                    "计划生成",
                    "待生成",
                    "未生成",
                    "生成失败",
                    "未推送",
                    "没有推送",
                    "推送失败",
                    "未提交",
                    "待提交",
                    "不存在",
                    "draft",
                    "for example",
                    "reference",
                    "not pushed",
                    "failed",
                ]
                .iter()
                .any(|s| context.contains(s))
            {
                return;
            }
            self.add(at, target);
        }
    }

    // A successful shell exit alone cannot establish what it produced. Only use
    // an explicit export receipt belonging to this invocation. Never parse shell text.
    pub(in crate::sessions) fn export(
        &mut self,
        id: &str,
        stamp: Option<&str>,
        output: &serde_json::Value,
        cwd: Option<&str>,
    ) {
        let decoded = output
            .as_str()
            .filter(|s| s.len() <= 64 * 1024 && s.trim_start().starts_with('{'))
            .and_then(|s| serde_json::from_str(s).ok());
        let output = decoded.as_ref().unwrap_or(output);
        if id.is_empty()
            || (output["success"] != true
                && output["ok"] != true
                && output["exit_code"] != 0
                && output["exitCode"] != 0)
            || crate::projects::writes::explicit_failure(output)
        {
            return;
        }
        let Some(at) = time(stamp) else { return };
        let Some(path) = [
            "artifact_path",
            "artifactPath",
            "exported_file",
            "exportedFile",
            "export_path",
            "exportPath",
        ]
        .iter()
        .find_map(|k| output[k].as_str())
        .and_then(|p| file(p, cwd)) else {
            return;
        };
        self.add(at, DeliveryTarget::File(path));
        if let Some(entry) = self.shown.last_mut() {
            entry.export_call = Some(id.to_owned());
        }
    }

    // Match a real git push invocation and its successful result by call ID.
    // Never turn a local commit, a branch name or a hash in prose into a URL.
    pub(in crate::sessions) fn tool(&mut self, id: &str, name: &str, input: &serde_json::Value) {
        if self.pushes.len() >= 32
            || id.is_empty()
            || !matches!(
                name,
                "exec_command" | "functions.exec_command" | "Bash" | "bash"
            )
        {
            return;
        }
        let parsed = input
            .as_str()
            .filter(|s| s.len() <= 8192)
            .and_then(|s| serde_json::from_str::<serde_json::Value>(s).ok());
        let args = parsed.as_ref().unwrap_or(input);
        if let Some(cmd) = args["cmd"].as_str().or_else(|| args["command"].as_str())
            && cmd.trim().starts_with("git push ")
            && !cmd.contains(['\n', ';', '|', '&', '<', '>', '\x60', '$'])
            && !cmd
                .split_whitespace()
                .any(|part| part == "--dry-run" || part == "-n")
        {
            self.pushes.insert(id.to_owned());
        }
    }

    pub(in crate::sessions) fn result(
        &mut self,
        id: &str,
        stamp: Option<&str>,
        output: &serde_json::Value,
        failed: bool,
        envelope: &serde_json::Value,
    ) {
        if !self.pushes.remove(id)
            || failed
            || crate::projects::writes::explicit_failure(envelope)
            || crate::projects::writes::explicit_failure(output)
        {
            return;
        }
        let Some(at) = time(stamp) else { return };
        let Some(text) = output
            .as_str()
            .or_else(|| output["output"].as_str())
            .filter(|s| s.len() <= 16384)
        else {
            return;
        };
        let ok = output["exit_code"] == 0
            || text
                .lines()
                .any(|s| matches!(s.trim(), "Process exited with code 0" | "Exit code: 0"));
        if !ok {
            return;
        }
        let mut origin = None;
        for line in text.lines() {
            if let Some(repo) = line.trim().strip_prefix("To ") {
                origin = Some(repo);
                continue;
            }
            let Some(repo) = origin else { continue };
            let fields = line.split_whitespace().collect::<Vec<_>>();
            if let [range, _, "->", _] = fields.as_slice()
                && let Some((old, new)) = range.split_once("..")
                && hash(old)
                && let Some(url) = commit(repo, new)
            {
                self.add(at, DeliveryTarget::Commit(url));
            }
        }
    }

    pub(in crate::sessions) fn finish(
        &mut self,
        writes: &[crate::projects::writes::FileWrite],
        cwd: Option<&str>,
    ) -> Vec<SessionDelivery> {
        // A structured write can establish that an export was produced, not
        // that an arbitrary project HTML page or Markdown source was delivered.
        let replies = std::mem::take(&mut self.shown);
        for write in writes.iter().rev().take(64).rev() {
            let Some(at) = time(write.occurred_at.as_deref()) else {
                continue;
            };
            for entry in write.files.iter().take(16) {
                if matches!(entry.operation.as_str(), "write" | "add" | "create")
                    && let Some(path) = file(&entry.path, cwd)
                    && path.parent().is_some_and(|p| {
                        p.components().any(|s| {
                            matches!(
                                s.as_os_str().to_str(),
                                Some(
                                    "output"
                                        | "outputs"
                                        | "exports"
                                        | "deliverables"
                                        | "visualizations"
                                        | "交付物"
                                        | "导出"
                                )
                            )
                        })
                    })
                {
                    self.add(at, DeliveryTarget::File(path));
                }
            }
        }
        self.shown.extend(replies);
        let mut shown = std::mem::take(&mut self.shown);
        shown.retain(|v| !self.inputs.contains(&v.target));
        shown
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn deliverable_export_needs_a_successful_receipt_and_excludes_inputs() {
        let mut list = Deliveries::default();
        let at = Some("2026-12-12T12:00:00Z");
        let cwd = Some("/work");
        list.link(None, "input.pdf", cwd, true, "");
        for value in [
            json!({"exit_code":0,"stdout":"saved: guess.pdf"}),
            json!({"success":false,"artifact_path":"failed.pdf"}),
            json!({"success":true,"artifact_path":"../outside.pdf"}),
            json!({"success":true,"artifact_path":"input.pdf"}),
            json!({"success":true,"artifact_path":"final.xlsx"}),
        ] {
            list.export("call", at, &value, cwd);
        }
        let shown = list.finish(&[], cwd);
        assert_eq!(shown.len(), 1);
        assert_eq!(shown[0].export_call.as_deref(), Some("call"));
        assert_eq!(
            shown[0].target,
            DeliveryTarget::File("/work/final.xlsx".into())
        );
    }

    #[test]
    fn only_safe_local_exports_and_direct_commit_links() {
        assert_eq!(
            file("export/%E6%8A%A5%E5%91%8A%201.html", Some("/work")).unwrap(),
            Path::new("/work/export/报告 1.html")
        );
        for path in [
            "../old.pdf",
            "%2e%2e/secrets.pdf",
            "file://host/report.html",
            ".git/report.html",
            "a%00.pdf",
            "report.html.js",
            "src/app.ts",
            "README.md",
            "https://example.org/page.html",
            "/home/name/.codex/auth.pdf",
        ] {
            assert!(file(path, Some("/work")).is_none(), "{path}");
        }
        for url in [
            "https://gitlab.com/g/inner/album/-/commit/1234567",
            "https://github.com/g/album/commit/abcdef012345",
        ] {
            assert!(is_commit_url(url));
        }
        for url in [
            "https://github.com/g/album",
            "https://gitlab.com/g/album/-/commit/main",
            "https://secret@github.com/g/album/commit/1234567",
            "https://github.com/g/album/commit/1234567?token=a",
            "https://github.com.invalid/g/album/commit/1234567",
            "https://github.com/g/album/pull/1",
        ] {
            assert!(!is_commit_url(url), "{url}");
        }
        let text = super::super::journal_text(
            "完成了[排序](file:///private/test.html) https://github.com/g/album/commit/1234567 和 `/Users/name/review.xlsx`。",
        );
        assert!(text.contains("排序"));
        assert!(!text.contains("github") && !text.contains("private") && !text.contains("name"));
    }

    #[test]
    fn separate_build_links_and_actual_example_changes_survive_context_filtering() {
        let mut found = Deliveries::default();
        let ts = Some("2026-12-14T02:00:00Z");
        let url = "https://github.com/team/album/commit/abcdef1234";
        for (label, subject) in [
            ("abcdef1", "示例提交"),
            ("abcdef1", "文档与示例，尚未推送"),
            ("1234567", "文档与示例"),
        ] {
            found.link(
                ts,
                url,
                None,
                false,
                &format!("| [{label}]({url}) | {subject} |"),
            );
        }
        found.link(ts, url, None, false, &format!("示例 [{url}]({url})"));
        assert!(found.shown.is_empty());
        found.link(
            ts,
            url,
            None,
            false,
            &format!("| [abcdef1]({url}) | 组件文档与示例 |"),
        );
        let footer =
            "[旧版备份](/work/old.zip) · [新版安装包](/work/new.pkg) · [验收记录](/work/report.md)";
        for path in ["/work/old.zip", "/work/new.pkg", "/work/report.md"] {
            found.link(ts, path, None, false, footer);
        }
        found.link(
            ts,
            "/work/not-ready.pkg",
            None,
            false,
            "未生成 [安装包](/work/not-ready.pkg) · [报告](/work/report.md)",
        );
        assert_eq!(found.shown.len(), 3);
        assert!(matches!(found.shown[0].target, DeliveryTarget::Commit(_)));
        assert!(matches!(&found.shown[1].target,DeliveryTarget::File(p) if p.ends_with("new.pkg")));
        assert!(
            matches!(&found.shown[2].target,DeliveryTarget::File(p) if p.ends_with("report.md"))
        );
    }

    #[test]
    fn git_receipt_needs_a_matching_push_and_success_and_uses_its_new_tip() {
        let mut found = Deliveries::default();
        let ts = Some("2026-12-14T02:00:00Z");
        let receipt = json!(
            "Process exited with code 0\nOutput:\nTo git@github.com:g/album.git\n    1a2b3c4..abcdef0  main -> main\n"
        );
        for (id, cmd) in [
            ("p", "git push origin main"),
            ("bad", "git push origin main"),
            ("dry", "git push --dry-run origin main"),
            ("log", "git log"),
        ] {
            found.tool(id, "exec_command", &json!({"cmd":cmd}));
            found.result(id, ts, &receipt, id == "bad", &json!({}));
        }
        found.result("orphan", ts, &receipt, false, &json!({}));
        let items = found.finish(&[], None);
        assert_eq!(items.len(), 1);
        assert_eq!(
            items[0].target,
            DeliveryTarget::Commit("https://github.com/g/album/commit/abcdef0".into())
        );
    }
}
