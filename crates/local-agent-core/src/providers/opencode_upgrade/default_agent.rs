//! Optional second file of a confirmed OpenCode archive. Never edit arbitrary
//! overrides, project settings, permissions or the body of an agent definition.
use super::*;
use crate::providers::Plan;
use serde::{Deserialize, Serialize};

fn conflict() -> ConfigError {
    ConfigError::new(
        "conflict",
        "OpenCode 默认智能体配置已变化，请重新核对两份文件",
    )
}

#[derive(Serialize, Deserialize, PartialEq, Eq)]
pub(in crate::providers) struct DefaultAgentEdit {
    name: String,
    group: String,
    relative: String,
    before: Vec<u8>,
    after: Vec<u8>,
    stamp: files::Stamp,
    detach: bool,
}

fn file_name(name: &str) -> Option<String> {
    (!name.is_empty()
        && name.len() <= 100
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_')))
    .then(|| format!("agents/{name}.md"))
}

fn unpin(bytes: &[u8], group: &str) -> Option<Vec<u8>> {
    let text = std::str::from_utf8(bytes).ok()?;
    let mut lines = text.split_inclusive('\n');
    let header = lines.next()?;
    if header.trim_end() != "---" {
        return None;
    }
    let expected = format!("model: {group}/local-agent-default");
    let mut pos = header.len();
    let mut range = None;
    let mut primary = false;
    for line in lines {
        let s = line.trim_end();
        if s == "---" {
            if !primary {
                return None;
            }
            let mut result = bytes.to_vec();
            result.drain(range?);
            return Some(result);
        }
        if s == expected && range.is_none() {
            range = Some(pos..pos + line.len());
        } else if s == "mode: primary" && !primary {
            primary = true;
        } else if s.contains(group)
            || s.contains("model")
            || s.starts_with("mode")
            || s.starts_with("variant")
            || s.starts_with("<<")
            || s.contains('\\')
        {
            return None;
        }
        pos += line.len();
    }
    None
}

impl DefaultAgentEdit {
    pub(super) fn plan(
        target: &Layer,
        group: &str,
        refs: &[String],
    ) -> Result<Option<Self>, ConfigError> {
        let Some(name) = target.document["default_agent"].as_str() else {
            return Ok(None);
        };
        let Some(relative) = file_name(name) else {
            return Ok(None);
        };
        if refs != [relative.as_str()] {
            return Ok(None);
        }
        let root = target.path.parent().ok_or_else(conflict)?;
        let snapshot = files::read(&root.join(&relative))?;
        let Some(before) = snapshot.bytes else {
            return Ok(None);
        };
        let Some(after) = unpin(&before, group) else {
            return Ok(None);
        };
        Ok(Some(Self {
            name: name.into(),
            group: group.into(),
            relative,
            before,
            after,
            stamp: snapshot.stamp,
            detach: true,
        }))
    }

    pub(in crate::providers) fn description(&self) -> String {
        if self.detach {
            format!(
                "同时移除 {} 的失效模型指定，让 {} 跟随 OpenCode 当前默认模型。提示词和权限保持不变",
                self.relative, self.name
            )
        } else {
            format!(
                "同时恢复 {} 原来的模型指定，旧网关可能仍然不可用",
                self.relative
            )
        }
    }

    fn path(&self, main: &Path) -> Result<PathBuf, ConfigError> {
        if file_name(&self.name).as_ref() != Some(&self.relative) {
            return Err(conflict());
        }
        Ok(main.parent().ok_or_else(conflict)?.join(&self.relative))
    }

    pub(in crate::providers) fn reference(&self) -> (&str, &str) {
        (&self.group, &self.relative)
    }

    pub(in crate::providers) fn reverse(&self, main: &Path) -> Result<Self, ConfigError> {
        let current = files::read(&self.path(main)?)?;
        if current.bytes.as_ref() != Some(&self.after) || current.stamp.mode != self.stamp.mode {
            return Err(conflict());
        }
        Ok(Self {
            name: self.name.clone(),
            group: self.group.clone(),
            relative: self.relative.clone(),
            before: self.after.clone(),
            after: self.before.clone(),
            stamp: current.stamp,
            detach: !self.detach,
        })
    }

    pub(in crate::providers) fn check_before(&self, main: &Path) -> Result<(), ConfigError> {
        if files::read(&self.path(main)?)?.stamp != self.stamp {
            return Err(conflict());
        }
        Ok(())
    }

    pub(in crate::providers) fn check_after(&self, main: &Path) -> Result<bool, ConfigError> {
        let agent = files::read(&self.path(main)?)?;
        Ok(agent.bytes.as_ref() == Some(&self.after) && agent.stamp.mode == self.stamp.mode)
    }

    // Drop the pin before removing its provider. Restore in reverse order.
    // Every intermediate state has a resolvable model even after process death.
    pub(in crate::providers) fn write(&self, main: &Path, plan: &Plan) -> Result<(), ConfigError> {
        self.check_before(main)?;
        let agent = self.path(main)?;
        let write_agent =
            || files::replace(&agent, &self.stamp, Some(&self.after), self.stamp.mode);
        let write_main = || {
            files::replace(
                main,
                &plan.before_stamp,
                plan.after.as_deref(),
                plan.after_mode,
            )
        };
        if self.detach {
            write_agent()?;
            opencode_config::check_route_allowlist(
                main,
                plan.before.as_deref(),
                plan.after.as_deref().ok_or_else(conflict)?,
            )?;
            write_main()
        } else {
            write_main()?;
            write_agent()
        }
    }

    // Undo a partial write only if both sides still exactly match our known
    // intermediate state. Preserve any external edits and surface a conflict.
    pub(in crate::providers) fn recover(
        &self,
        main: &Path,
        plan: &Plan,
        current: &files::Stamp,
    ) -> Result<(bool, bool), ConfigError> {
        let path = self.path(main)?;
        let agent = files::read(&path)?;
        let main_done = current.digest == plan.after.as_deref().map(files::hash)
            && current.mode == plan.after_mode;
        let pin_done =
            agent.bytes.as_ref() == Some(&self.after) && agent.stamp.mode == self.stamp.mode;
        if self.detach && *current == plan.before_stamp && pin_done {
            files::replace(&path, &agent.stamp, Some(&self.before), self.stamp.mode)?;
        } else if !self.detach && main_done && agent.stamp == self.stamp {
            files::replace(
                main,
                current,
                plan.before.as_deref(),
                plan.before_stamp.mode,
            )?;
        }
        Ok((
            main_done && pin_done,
            *current == plan.before_stamp && agent.stamp == self.stamp,
        ))
    }
}
