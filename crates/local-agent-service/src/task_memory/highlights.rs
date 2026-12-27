//! The index carries categories only. Reopen evidence just for the requested page.
use super::*;
use chrono::NaiveDate;
use decisions::{Review, Version};

fn current(task: &Task, day: NaiveDate) -> impl DoubleEndedIterator<Item = &Entry> {
    task.entries
        .iter()
        .filter(move |e| e.author == "用户" && !task.expired(e, day))
}

pub(super) fn history_reason(task: &Task, day: NaiveDate) -> Option<&'static str> {
    if task.review == Some(Review::Withdrawn) {
        return Some(match task.retirement {
            Some(decisions::Retirement::Superseded) => "superseded",
            Some(decisions::Retirement::Obsolete) => "obsolete",
            _ => "withdrawn",
        });
    }
    // An assistant report must not keep a retired user decision alive.
    let mut reason = None;
    for e in task.entries.iter().rev().filter(|e| e.author == "用户") {
        let Some(inactive) = task.inactive_reason(e, day) else {
            return task.task_only().then_some("taskOnly");
        };
        reason.get_or_insert(inactive);
    }
    reason
}

pub(super) fn category(task: &Task, day: NaiveDate) -> &'static str {
    let mut preference = false;
    for e in current(task, day).filter(|e| e.agreement()) {
        if !intent::preference(&e.text) {
            return "agreement";
        }
        preference = true;
    }
    if preference {
        return "preference";
    }
    if let Some(e) = task.entries.iter().rev().find(|e| e.author == "用户")
        && current(task, day).next().is_none()
    {
        if intent::temporary(&e.text) {
            return "temporary";
        }
        if e.agreement() {
            return if intent::preference(&e.text) {
                "preference"
            } else {
                "agreement"
            };
        }
    }
    "progress"
}

pub(super) fn group(task: &Task, day: NaiveDate) -> &'static str {
    if history_reason(task, day).is_some() {
        "history"
    } else if matches!(task.review, Some(Review::Conflict | Review::Uncertain)) {
        "review"
    } else if current(task, day).any(Entry::agreement) {
        "agreement"
    } else {
        "progress"
    }
}

pub(super) fn excerpt(task: &Task, day: NaiveDate) -> Option<Value> {
    // Never present assistant reports, failures or inferred search aliases as a user's decision.
    let e = current(task, day)
        .rev()
        .min_by_key(|e| match e.kind {
            Kind::Decision => 0,
            Kind::Constraint => 1,
            Kind::FollowUp => 2,
            Kind::Goal => 3,
            _ => 4,
        })
        .filter(|e| !matches!(e.kind, Kind::Report | Kind::Failure))?;
    let render = |entry: &Entry| {
        let (text, truncated) = clean(&entry.text, 160);
        json!({"text":text,"truncated":truncated,"kind":entry.kind,"validThrough":
            entry.valid_through.clone().or_else(|| lifetime::deadline(&entry.text,entry.at.as_deref()))})
    };
    let mut primary = render(e);
    if task.historical_discussion() {
        primary["discussion"] = json!(true);
        return Some(primary);
    }
    if let Some(topic) = &task.topic
        && task.automatic
        && !task.auto_use.paused
        && task.expired_keys(day).is_empty()
    {
        primary["explanation"] = json!(topic.explanation(&e.key));
        if primary["explanation"].is_string() {
            return Some(primary);
        }
    }
    if e.agreement() {
        let mut seen = HashSet::from([e.text.as_str()]);
        let other: Vec<_> = current(task, day)
            .rev()
            .filter(|item| item.agreement() && seen.insert(item.text.as_str()))
            .take(2)
            .map(render)
            .collect();
        if !other.is_empty() {
            primary["additional"] = json!(other);
        }
    }
    Some(primary)
}

pub(super) fn page(ctx: &Context<'_>, versions: Vec<Version>) -> ApiResult {
    if versions.is_empty() || versions.len() > 50 {
        return Err(error("每次可核对 1 至 50 项记忆。".into()));
    }
    let day = maintenance::today();
    let mut checked = versions;
    let tasks = {
        let db = store::open(ctx.state)?;
        checked
            .iter()
            .map(|version| {
                let task = store::get_from(&db, &version.id, version.revision)?;
                ctx.visible(&task).then_some(task).ok_or_else(changed)
            })
            .collect::<Result<Vec<_>>>()?
    };
    let library = if tasks
        .iter()
        .any(|t| matches!(t.review, Some(Review::Conflict | Review::Uncertain)))
    {
        store::tasks(ctx.state)?
    } else {
        Vec::new()
    };
    let mut rows = Vec::new();
    let mut assessments = Vec::new();
    let mut verified = ctx.page_verifier();
    for task in tasks {
        let mut row = json!({"id":task.id, "revision":task.revision});
        if group(&task, day) != "history" && verified(&task) {
            row["verified"] = json!(true);
            if task.progress_only()
                && let Some(check) = task.pending_check(day)
            {
                row["pendingCheck"] = json!(check);
            }
            let lines = task.progress_lines(day);
            if !lines.is_empty() {
                row["progressLines"] = json!(lines);
            }
            row["excerpt"] = json!(excerpt(&task, day));
            if task.topic.is_some() {
                row["amendmentCount"] = json!(task.amendments().len());
            }
            if matches!(task.review, Some(Review::Conflict | Review::Uncertain))
                && let Some(old) = decisions::unique_previous(ctx, &task, &library)
                && verified(old)
            {
                checked.push(Version::from(old));
                row["previous"] = json!(excerpt(old, day));
                if let Some(retained) = maintenance::retained(old, &task) {
                    row["retainedCount"] = json!(retained.len());
                }
            }
        }
        if row["verified"] == true && task.topic.is_some() && task.automatic {
            assessments.push((rows.len(), task));
        }
        rows.push(row);
    }
    // Parsing native transcripts must not hold the configuration or writer locks.
    ctx.publish(|| {
        if day != maintenance::today() {
            return Err(changed());
        }
        let db = store::open(ctx.state)?;
        let mut check = db
            .prepare("SELECT 1 FROM task_memory_v1 WHERE id=? AND revision=?")
            .map_err(|_| unavailable())?;
        for version in checked {
            if !check
                .exists(rusqlite::params![version.id, version.revision])
                .map_err(|_| unavailable())?
            {
                return Err(changed());
            }
        }
        for (index, task) in assessments {
            if let Some(mut facts) = history::project_facts(ctx, &task) {
                if let Some(fields) = facts.as_object_mut() {
                    fields.remove("sources");
                }
                if facts["relation"] == "inconsistent"
                    && let Some(excerpt) = rows[index]["excerpt"].as_object_mut()
                {
                    excerpt.remove("explanation");
                }
                rows[index]["assessment"] = facts;
            }
        }
        json_value(json!({"scope":ctx.scope,"data":{"items":rows}}))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_requests_do_not_create_project_rules_or_unfinished_tasks() {
        let day = NaiveDate::from_ymd_opt(2026, 4, 15).unwrap();
        let mut task:Task=serde_json::from_value(json!({
          "id":"t","revision":2,"automatic":true,"title":"版本计划","projectId":"p",
          "origins":{"s":"source"},"updatedAt":"2026-04-10T00:00:00Z","partial":false,
          "entries":[{"key":"x","sessionId":"s","eventId":"1","kind":"constraint","author":"用户","text":"按照这个计划分 7 个 commit 提交到 main"}]
        })).unwrap();
        assert_eq!(history_reason(&task, day), Some("taskOnly"));
        task.entries[0].text = "每次发布前必须验证全部 7 个 commit".into();
        assert_eq!(group(&task, day), "agreement");
        task.entries[0].kind = Kind::FollowUp;
        task.entries[0].text = "请 review 这份文档".into();
        assert_eq!(group(&task, day), "history");
        task.automatic = false;
        assert_eq!(group(&task, day), "progress");
        task.automatic = true;
        task.entries[0].text = "下一步验证导航键".into();
        assert_eq!(group(&task, day), "progress");
    }

    #[test]
    fn excerpt_follows_the_current_user_and_separates_review_from_history() {
        let day = NaiveDate::from_ymd_opt(2026, 4, 15).unwrap();
        let mut task: Task = serde_json::from_value(json!({
            "id":"test","revision":1,"title":"账单导出","projectId":"project",
            "origins":{"s":"source"},"updatedAt":"2026-04-10T00:00:00Z","partial":false,
            "entries":[
                {"key":"old","sessionId":"s","eventId":"1","author":"用户","kind":"decision","text":"CSV","validThrough":"2026-04-14"},
                {"key":"a","sessionId":"s","eventId":"2","author":"助手","kind":"report","text":"完成"},
                {"key":"b","sessionId":"s","eventId":"3","author":"用户","kind":"followUp","text":"复核时区"},
                {"key":"c","sessionId":"s","eventId":"4","author":"用户","kind":"constraint","text":"仅 JSON"}
            ]
        })).unwrap();
        assert_eq!(group(&task, day), "agreement");
        assert_eq!(excerpt(&task, day).unwrap()["text"], "仅 JSON");
        task.entries.pop();
        assert_eq!(group(&task, day), "progress");
        assert_eq!(excerpt(&task, day).unwrap()["text"], "复核时区");
        task.automatic = true;
        task.review = Some(Review::Conflict);
        assert_eq!(group(&task, day), "review");
        task.review = Some(Review::Withdrawn);
        assert_eq!(group(&task, day), "history");
        task.entries.pop();
        assert!(excerpt(&task, day).is_none());
        task.entries.pop();
        task.review = Some(Review::Conflict);
        assert_eq!(group(&task, day), "history");
    }
}
