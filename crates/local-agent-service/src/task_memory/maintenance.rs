//! Local-only lifecycle rules. A preference never becomes a prompt or a grant.
use super::*;
use chrono::{Days, NaiveDate};
use local_agent_core::sessions::task_memory::Candidate;

pub(super) fn today() -> NaiveDate {
    chrono::Local::now().date_naive()
}

impl Task {
    pub(super) fn expired(&self, e: &Entry, day: NaiveDate) -> bool {
        self.inactive_reason(e, day).is_some()
    }

    pub(super) fn inactive_reason(&self, e: &Entry, day: NaiveDate) -> Option<&'static str> {
        if e.author == "用户" {
            if intent::temporary(&e.text) {
                return Some("temporary");
            }
            if intent::obsolete(&e.text) {
                return Some("obsolete");
            }
            if intent::completed(&e.text) {
                return Some("completed");
            }
        }
        if let Some(date) = e
            .valid_through
            .as_deref()
            .and_then(|s| s.parse::<NaiveDate>().ok())
            .or_else(|| lifetime::until(&e.text, e.at.as_deref()))
        {
            return (day > date).then_some("expired");
        }
        if !e.is_progress() {
            return None;
        }
        let at = if self.automatic {
            e.at.as_deref()
        } else {
            Some(self.updated_at.as_str())
        };
        lifetime::source_day(at)
            .and_then(|day| day.checked_add_days(Days::new(30)))
            .filter(|limit| day >= *limit)
            .map(|_| "expired")
    }

    pub(super) fn expired_keys(&self, day: NaiveDate) -> Vec<&str> {
        self.entries
            .iter()
            .filter(|e| self.expired(e, day))
            .map(|e| e.key.as_str())
            .collect()
    }
    pub(super) fn has_current_user(&self) -> bool {
        let day = today();
        self.entries
            .iter()
            .any(|e| e.author == "用户" && !self.expired(e, day))
    }
}

// Only collapse affirmative, single-valued assignments from the entire turn.
// Similarity, a model's field labels and a matching title are not equality.
fn assignment(text: &str) -> Option<String> {
    let text = text.trim_end_matches(['。', '.']).trim_end();
    let text = ["最终决定，", "我决定，", "我们决定，", "正式决定，"]
        .iter()
        .find_map(|p| text.strip_prefix(p))
        .unwrap_or(text)
        .trim_start();
    if !decisions::safe_decision(text) {
        return None;
    }
    let (subject, value) = [
        "统一采用",
        "统一使用",
        "使用",
        "采用",
        "选用",
        "固定为",
        "格式为",
        " always uses ",
        " uses ",
    ]
    .iter()
    .filter_map(|verb| text.split_once(verb))
    .min_by_key(|(title, _)| title.len())?;
    let subject = subject.trim();
    if subject.chars().filter(|c| c.is_alphanumeric()).count() < 3
        || subject.contains(['，', ',', '。', '；', ';', '\n', ':', '：'])
    {
        return None;
    }
    // Collapse only the connective. Preserve any remaining clauses, including
    // identifiers, their case, signs and conditions, byte for byte.
    let (value, tail) = value.split_at(value.find(['，', ',']).unwrap_or(value.len()));
    let value = value.trim();
    let suffix = value
        .strip_suffix("格式")
        .or_else(|| value.strip_suffix(" format"))
        .unwrap_or(value)
        .trim_end();
    let canonical =
        if let Some(fmt) = format_value(suffix).filter(|fmt| fmt.eq_ignore_ascii_case(suffix)) {
            fmt
        } else if matches!(
            value,
            "UTC 时区" | "UTC时区" | "UTC time zone" | "UTC timezone"
        ) {
            "UTC time zone"
        } else if let Some((field, code)) = value.rsplit_once(' ')
            && ["代号", "编号", "编码", "代码", "标识", " code", " ID"]
                .iter()
                .any(|k| field.ends_with(k))
            && field.chars().all(|ch| ch.is_alphanumeric() || ch == ' ')
            && (2..=64).contains(&code.len())
            && code.bytes().any(|c| c.is_ascii_digit())
            && code
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b'.'))
        {
            // Match the entire field and value. Never fold identifiers or
            // infer equivalence from a shared project or similar title.
            value
        } else {
            return None;
        };
    Some(format!(
        "assignment:{:x}",
        Sha256::digest(json!([subject, canonical, tail]).to_string())
    ))
}

pub(super) fn decision_key(text: &str, at: Option<&str>) -> String {
    // Identical relative lifetimes on different days may be a renewal.
    if let Some(date) = lifetime::deadline(text, at) {
        return format!(
            "dated:{:x}",
            Sha256::digest(json!([text, date]).to_string())
        );
    }
    if let Some(key) = assignment(text) {
        return key;
    }
    format!("{:x}", Sha256::digest(text.as_bytes()))
}

// Preserve case, identifiers, qualifiers, punctuation and signs in free text.
// Only OpenCode wraps text in JSON.
pub(super) fn fingerprint(c: &Candidate, agent: &str) -> Option<String> {
    if c.author != "用户" || c.truncated || c.text.contains("[已隐藏") {
        return None;
    }
    let decoded = (agent == "opencode")
        .then(|| serde_json::from_str::<String>(&c.text).ok())
        .flatten();
    let text = decoded.as_deref().unwrap_or(&c.text).trim();
    (!text.is_empty()).then(|| decision_key(text, c.at.as_deref()))
}

// For legacy commands the complete decision is stored verbatim, while an
// organizer's shortened excerpt must never stand in for its source turn.
pub(super) fn stored_key(e: &Entry) -> Option<String> {
    if e.author != "用户" || e.kind != Kind::Decision {
        return None;
    }
    if e.fields.is_empty() {
        return Some(decision_key(&e.text, e.at.as_deref()));
    }
    e.fingerprint.clone()
}

pub(super) fn remember_duplicates(ctx: &Context<'_>, keys: &[String]) -> Result<()> {
    let db = store::open(ctx.state)?;
    let tx = db.unchecked_transaction().map_err(|_| unavailable())?;
    for key in keys {
        store::exclude(&tx, key)?;
    }
    tx.commit().map_err(|_| unavailable())
}

fn field_key(key: &str) -> &str {
    match key {
        "格式" | "导出格式" | "文件格式" | "输出格式" | "format" | "fileformat"
        | "exportformat" | "outputformat" => "格式",
        "时区" | "timezone" => "时区",
        "批次代号" | "批次编号" | "batchcode" => "批次代号",
        "交接代号" | "handoffcode" => "交接代号",
        "回复语言" | "回答语言" | "responselanguage" => "回复语言",
        _ => key,
    }
}

fn topic(t: &Task) -> String {
    t.title
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

fn keys(t: &Task) -> Option<HashSet<&str>> {
    let mut keys = HashSet::new();
    for e in &t.entries {
        if e.author != "用户"
            || !matches!(e.kind, Kind::Decision | Kind::Constraint)
            || e.fields.is_empty()
        {
            return None;
        }
        for f in &e.fields {
            let key = field_key(&f.key);
            if key.is_empty() || !keys.insert(key) {
                return None;
            }
        }
    }
    Some(keys)
}

// This is only a proposal until the user accepts the exact pair of revisions.
// Reconstruct retained excerpts from verified fields, never copy the entire
// superseded sentence or its search topics.
pub(super) fn retained(old: &Task, new: &Task) -> Option<Vec<Entry>> {
    let day = today();
    if new.review != Some(decisions::Review::Conflict)
        || old.project_id != new.project_id
        || topic(old) != topic(new)
        || !new.expired_keys(day).is_empty()
    {
        return None;
    }
    let before = keys(old)?;
    let after = keys(new)?;
    if before.is_disjoint(&after) {
        return None;
    }
    let mut out = Vec::new();
    let mut sessions: HashSet<_> = new.origins.keys().collect();
    for prior in &old.entries {
        if old.expired(prior, day) {
            continue;
        }
        let mut entry = prior.clone();
        entry.fields.retain(|f| !after.contains(field_key(&f.key)));
        if entry.fields.is_empty() {
            continue;
        }
        if entry.fields.len() != prior.fields.len() {
            // A model can quote a whole sentence for more than one field.
            // An overlapping excerpt would carry a superseded value forward.
            for removed in prior
                .fields
                .iter()
                .filter(|f| after.contains(field_key(&f.key)))
            {
                if entry.fields.iter().any(|f| {
                    f.text.contains(&removed.text)
                        || removed.text.contains(&f.text)
                        || (field_key(&removed.key) == "格式"
                            && format_value(&removed.text)
                                .is_some_and(|fmt| f.text.to_ascii_uppercase().contains(fmt)))
                }) {
                    return None;
                }
            }
            entry.fingerprint = None;
        }
        entry.text = entry
            .fields
            .iter()
            .map(|f| f.text.as_str())
            .collect::<Vec<_>>()
            .join("，");
        if new.entries.iter().any(|e| e.key == entry.key) {
            return None;
        }
        sessions.insert(&prior.session_id);
        out.push(entry);
    }
    if out.is_empty() || out.len() + new.entries.len() > 6 || sessions.len() > MAX_SESSIONS {
        return None;
    }
    Some(out)
}

pub(super) fn merge(
    ctx: &Context<'_>,
    id: &str,
    revision: u32,
    replaces: decisions::Version,
) -> ApiResult {
    let mut task = ctx.checked(id, revision)?;
    let old = decisions::previous(ctx, &task)?.ok_or_else(changed)?;
    if decisions::Version::from(&old) != replaces {
        return Err(changed());
    }
    let keep = retained(&old, &task).ok_or_else(changed)?;
    for e in &keep {
        task.origins
            .insert(e.session_id.clone(), old.origins[&e.session_id].clone());
    }
    correction(&mut task, &old);
    task.entries.splice(0..0, keep);
    task.review = None;
    task.automatic = false;
    task.partial |= old.partial;
    task.revision = revision.checked_add(1).ok_or_else(changed)?;
    task.updated_at = chrono::Utc::now().to_rfc3339();
    ctx.evidence(&old)?;
    ctx.evidence(&task)?;
    ctx.publish(|| {
        let db = store::open(ctx.state)?;
        let tx = db.unchecked_transaction().map_err(|_| unavailable())?;
        let fresh = ctx.checked(id, revision)?;
        let active = decisions::previous(ctx, &fresh)?.ok_or_else(changed)?;
        if decisions::Version::from(&active) != replaces || !task.expired_keys(today()).is_empty() {
            return Err(changed());
        }
        store::save(ctx.state, &task)?;
        automatic::manual_change(ctx.state, &task.project_id)?;
        commands::pending::retire(&tx, &active)?;
        decisions::retire(ctx.state, active, decisions::Retirement::Superseded)?;
        tx.commit().map_err(|_| unavailable())?;
        ctx.state.readonly.memory_shares.revoke(&task.id)?;
        json_value(json!(decisions::Version::from(&task)))
    })
}

// Only learn a small vocabulary of non-sensitive values. Do not infer
// identifiers, client names or free text as project-wide defaults.
pub(super) fn format_value(text: &str) -> Option<&'static str> {
    const FORMATS: [&str; 12] = [
        "CSV", "JSON", "JSONL", "XLSX", "TSV", "PDF", "SVG", "XML", "YAML", "PARQUET", "MARKDOWN",
        "HTML",
    ];
    let mut found = text
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter_map(|token| FORMATS.into_iter().find(|f| f.eq_ignore_ascii_case(token)));
    let value = found.next()?;
    found.all(|other| other == value).then_some(value)
}

fn format_of(entry: &Entry) -> Option<&'static str> {
    if entry.author != "用户" || entry.kind != Kind::Decision {
        return None;
    }
    if entry.fields.is_empty() {
        if !entry.text.contains("格式") && !entry.text.to_ascii_lowercase().contains("format") {
            return None;
        }
        return format_value(&entry.text);
    }
    entry
        .fields
        .iter()
        .find(|f| field_key(&f.key) == "格式")
        .and_then(|f| format_value(&f.text))
}

pub(super) fn correction(task: &mut Task, prior: &Task) {
    if topic(task) != topic(prior)
        || task.project_id != prior.project_id
        || prior.review == Some(decisions::Review::Withdrawn)
    {
        return;
    }
    let day = today();
    let mut old = prior
        .entries
        .iter()
        .filter(|e| !prior.expired(e, day))
        .filter_map(format_of);
    let Some(previous) = old.next() else {
        return;
    };
    if old.next().is_some() {
        return;
    }
    for e in &mut task.entries {
        if format_of(e).is_some_and(|now| now != previous) {
            e.corrected_format = true;
        }
    }
}

pub(super) fn preserve(task: &mut Task, prior: &Task) {
    if topic(task) != topic(prior) {
        return;
    }
    for e in &mut task.entries {
        if let Some(old) = prior
            .entries
            .iter()
            .find(|v| v.key == e.key && v.kind == e.kind && v.text == e.text)
        {
            e.fields.clone_from(&old.fields);
            e.fingerprint.clone_from(&old.fingerprint);
            e.corrected_format = old.corrected_format;
            e.valid_through.clone_from(&old.valid_through);
        }
    }
    correction(task, prior);
}

pub(super) fn preference(ctx: &Context<'_>, task: &Task) -> Result<Option<Value>> {
    let day = today();
    if task.review == Some(decisions::Review::Withdrawn) {
        return Ok(None);
    }
    let Some(value) = task
        .entries
        .iter()
        .filter(|e| !task.expired(e, day))
        .find_map(format_of)
    else {
        return Ok(None);
    };
    let tasks = store::tasks(ctx.state)?;
    let visible = tasks
        .iter()
        .filter(|t| t.project_id == task.project_id && ctx.visible(t));
    Ok(consensus(visible, day)
        .map(|(format, count)| json!({"format":format,"count":count,"matches":value==format})))
}

fn consensus<'a>(
    tasks: impl Iterator<Item = &'a Task>,
    day: NaiveDate,
) -> Option<(&'static str, usize)> {
    let mut values = HashSet::new();
    let mut titles = HashSet::new();
    for task in tasks.filter(|t| !t.automatic && t.review.is_none()) {
        for entry in &task.entries {
            if entry.corrected_format
                && !task.expired(entry, day)
                && let Some(format) = format_of(entry)
            {
                values.insert(format);
                titles.insert(topic(task));
            }
        }
    }
    (values.len() == 1 && titles.len() >= 2).then(|| (*values.iter().next().unwrap(), titles.len()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use decisions::Review;

    fn task(title: &str, format: &str) -> Task {
        serde_json::from_value(json!({
            "id":"a", "projectId":"p", "title":title, "revision":1, "origins":{"s":"source"},
            "updatedAt":"2026-01-01T12:00:00+08:00","partial":false,
            "entries":[{"key":"k","author":"用户","kind":"decision","sessionId":"s","eventId":"i",
                "text":format!("格式为 {format}"), "fields":[{"key":"格式","text":format}]}]
        }))
        .unwrap()
    }

    #[test]
    fn classify_only_user_evidence_and_never_recall_inactive_entries() {
        let day = today();
        let mut t = task("审计报告", "CSV");
        for (text, category, reason) in [
            ("我习惯使用深色图表", "preference", None),
            ("I prefer a short executive summary", "preference", None),
            ("项目统一使用短标题", "agreement", None),
            ("下一步核对签收记录", "progress", None),
            ("核对签收记录已完成", "progress", Some("completed")),
            ("旧模板已作废", "agreement", Some("obsolete")),
            ("旧模板 is no longer valid", "agreement", Some("obsolete")),
            (
                "Use A4 for this session only",
                "temporary",
                Some("temporary"),
            ),
        ] {
            t.entries[0].text = text.into();
            t.entries[0].at = Some(chrono::Utc::now().to_rfc3339());
            t.updated_at = chrono::Utc::now().to_rfc3339();
            assert_eq!(highlights::category(&t, day), category, "{text}");
            assert_eq!(highlights::history_reason(&t, day), reason, "{text}");
            assert_eq!(
                highlights::group(&t, day) == "history",
                reason.is_some(),
                "{text}"
            );
            assert_eq!(
                injection::included(&t, "other", true).is_empty(),
                reason.is_some(),
                "{text}"
            );
            assert_eq!(
                injection::included(&t, "other", false).is_empty(),
                reason.is_some() || category == "progress",
                "{text}"
            );
        }
        t.review = Some(Review::Withdrawn);
        assert_eq!(highlights::history_reason(&t, day), Some("withdrawn"));
        t.retirement = Some(decisions::Retirement::Superseded);
        assert_eq!(highlights::history_reason(&t, day), Some("superseded"));
    }

    #[test]
    fn identical_identifier_assignments_merge_without_losing_field_or_scope() {
        let digest = |text| decision_key(text, None);
        let key = digest("物流对接统一采用仓库编号 SDS-79");
        assert_eq!(key, digest("物流对接统一使用仓库编号 SDS-79"));
        for other in [
            "物流对接统一采用仓库编号 sds-79",
            "物流对接统一采用仓库编号 SDS-78",
            "物流对接使用商品编号 SDS-79",
            "物流对接使用仓库编号 SDS-79，仅限华北",
            "报表对接使用仓库编号 SDS-79",
        ] {
            assert_ne!(key, digest(other));
        }
    }

    #[test]
    fn dates_are_inclusive_and_only_followups_age_out() {
        let deadline = |text: &str| lifetime::deadline(text, None);
        assert_eq!(deadline("发布日 2025-02-04，订单号 2025-01-01"), None);
        assert_eq!(deadline("valid until 2025-02-29"), None);
        assert_eq!(deadline("有效至 2026-01-010"), None);
        assert_eq!(
            deadline("VALID THROUGH 2026-01-30").as_deref(),
            Some("2026-01-30")
        );
        let day = "2026-01-31".parse().unwrap();
        let mut t = task("账单", "CSV");
        assert!(t.expired_keys(day).is_empty());
        t.entries[0].kind = Kind::FollowUp;
        assert_eq!(t.expired_keys(day), ["k"]);
        t.entries[0].valid_through = deadline("有效期至：2026-01-31");
        assert!(t.expired_keys(day).is_empty());
        assert_eq!(t.expired_keys(day.succ_opt().unwrap()), ["k"]);
        t.entries[0].valid_through = Some("2000-01-31".into());
        t.entries.push(task("账单", "PDF").entries.remove(0));
        assert!(t.handoff().contains("PDF"));
        assert!(!t.handoff().contains("CSV"));
    }

    #[test]
    fn a_partial_update_keeps_only_disjoint_verified_fields() {
        let mut old = task("账单", "JSONL");
        old.entries[0].fields.push(Field {
            key: "批次代号".into(),
            text: "批次代号为 TM-17".into(),
        });
        old.entries[0].fingerprint = Some("old".into());
        let mut new = task("账单", "XLSX");
        new.entries[0].fields[0].key = "导出格式".into();
        new.entries[0].key = "other".into();
        new.review = Some(Review::Conflict);
        let kept = retained(&old, &new).unwrap();
        assert_eq!(kept[0].text, "批次代号为 TM-17");
        assert_eq!(kept[0].session_id, "s");
        assert!(kept[0].fingerprint.is_none());
        new.title = "另一个账单".into();
        assert!(retained(&old, &new).is_none());
        new.title = "账单".into();
        old.entries[0].fields[1].text = "格式为 JSONL，批次代号为 TM-17".into();
        assert!(retained(&old, &new).is_none());
        old.entries[0].fields[1].key = "format".into();
        assert!(retained(&old, &new).is_none());
    }

    #[test]
    fn preferences_require_converging_user_corrections_on_distinct_current_tasks() {
        let day = today();
        let mut one = task("订单", "CSV");
        let mut two = task("物流", "CSV");
        correction(&mut one, &task("订单", "XML"));
        assert_eq!(consensus([&one, &one, &two].into_iter(), day), None);
        correction(&mut two, &task("物流", "XLSX"));
        assert_eq!(consensus([&one, &two].into_iter(), day), Some(("CSV", 2)));
        let mut three = task("对账", "JSONL");
        correction(&mut three, &task("对账", "JSON"));
        assert_eq!(consensus([&one, &two, &three].into_iter(), day), None);
        two.review = Some(Review::Withdrawn);
        assert_eq!(consensus([&one, &two].into_iter(), day), None);
        assert_eq!(format_value("CSV 或 PDF"), None);
        assert_eq!(format_value("CLIENTID"), None);
    }

    #[test]
    fn only_identical_complete_user_turns_across_clients_are_duplicates() {
        let mut c = Candidate {
            key: "key".into(),
            session_id: "sid".into(),
            event_id: "eid".into(),
            at: None,
            author: "用户",
            kind: Kind::Decision,
            text: " 导出批次 Ab-11 ".into(),
            truncated: false,
        };
        let a = fingerprint(&c, "claude");
        assert!(a.is_some());
        c.text = serde_json::to_string("导出批次 Ab-11").unwrap();
        assert_eq!(a, fingerprint(&c, "opencode"));
        c.text = "导出批次 ab-11".into();
        assert_ne!(a, fingerprint(&c, "opencode"));
        c.truncated = true;
        assert!(fingerprint(&c, "claude").is_none());
    }

    #[test]
    fn equivalent_assignments_require_the_full_subject_value_and_qualifiers() {
        let digest = |s| decision_key(s, None);
        let base = digest("青枣结算统一采用 JSONL 格式。");
        for s in [
            "青枣结算采用JSONL格式",
            "最终决定，青枣结算使用jsonl格式",
            "青枣结算格式为 JSONL",
        ] {
            assert_eq!(digest(s), base);
        }
        assert_eq!(
            digest("NorthLedger uses CSV format."),
            digest("NorthLedger always uses CSV")
        );
        assert_eq!(
            digest("积分日结采用 UTC 时区"),
            digest("积分日结统一使用UTC时区")
        );
        for s in [
            "青枣结算统一采用 JSON 格式。",
            "青枣结算采用JSONL格式，限内网",
            "青枣结算暂时采用JSONL格式",
            "青枣结算不要使用JSONL格式",
            "青枣结算采用JSONL格式？",
            "青枣对账采用JSONL格式",
            "青枣结算使用JSONL格式，有效期为3天",
        ] {
            assert_ne!(digest(s), base, "{s}");
        }
        let code = digest("青枣结算使用CSV格式，代号Ka-1");
        assert_eq!(code, digest("青枣结算统一采用 CSV 格式，代号Ka-1"));
        assert_ne!(code, digest("青枣结算使用CSV格式，代号ka-1"));
        let limited = "青枣结算采用JSONL，有效期为7天";
        assert_ne!(
            decision_key(limited, Some("2024-01-01T11:00:00Z")),
            decision_key(limited, Some("2024-01-02T11:00:00Z"))
        );
    }

    #[test]
    fn old_decisions_lose_weight_but_do_not_age_out_or_refresh_from_reads() {
        let mut old = task("账单归档", "CSV");
        let day = "2026-05-31".parse().unwrap();
        old.entries[0].at = Some("2025-01-03T09:30:00Z".into());
        old.updated_at = "2026-05-31T09:00:00Z".into();
        assert_eq!(lifetime::search_penalty(&old, day), 0.);
        old.automatic = true;
        old.review = Some(Review::Applied);
        let aged = lifetime::search_penalty(&old, day);
        assert!(aged > 0. && old.expired_keys(day).is_empty());
        old.entries[0].valid_through = Some(day.to_string());
        assert_eq!(lifetime::search_penalty(&old, day), 0.);
        let expired = lifetime::search_penalty(&old, day.succ_opt().unwrap());
        assert!(expired > aged);
        old.review = Some(Review::Withdrawn);
        assert_eq!(lifetime::search_penalty(&old, day), expired);
    }
}
