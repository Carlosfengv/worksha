//! Only a verified live write, its bounded local retry, or an explicit manual
//! save can commit. Scanning history alone cannot authorize a write.
use super::*;
use automatic::{Config, Grant, Rule};
use local_agent_core::sessions::task_memory::Candidate;

pub(super) mod pending;
pub(super) mod recovery;

pub(super) const UNVERIFIED: &str = "没能核对当前会话，没有改动记忆。请稍后重试。";
pub(super) const INCOMPLETE: &str =
    "未能完成这次记忆操作。请在 Worksha 会话记忆中核对结果，若显示「待补存」可一键补存。";
const UNCLEAR: &str = "没有改动记忆。请明确说「记住：任务名，具体约定」或「忘记：完整任务名」。";
const PROTECTED: &str = "没有改动记忆。请在 Worksha 项目记忆中核对这项记录。";
const PREFERENCE: &str = "已记住这条偏好，仅在当前项目中使用。";
const TEMPORARY: &str = "这是临时要求，没有保存到项目记忆。";
const OBSOLETE: &str = "这条内容标明已失效，没有保存为当前约定。";
const SAVED: &str = "已记住这条项目约定。";
const RECOVERED: &str = "已补存这条项目约定。";
const AUTOMATIC: &str = "已自动补存这条项目约定。";
const RETRYING: &str =
    "暂时未能保存这条约定。Worksha 将在本机自动重试，最多 3 次。可在会话记忆中核对或手动补存。";
const DUPLICATE: &str = "已合并重复约定，保留原记忆和来源。";
const CONFLICT: &str = "已有相关决定，新建议已留在 Worksha 等你核对，原决定未变。";
const FORGOTTEN: &str = "已忘记这条自动决定。原会话和已发出的内容仍然保留。";
const EXPIRED: &str = "这条约定已过期，没有记住。";

#[derive(Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum SavedVia {
    Command,
    Retry,
}

#[derive(Serialize, Deserialize)]
pub(super) struct Receipt {
    session: String,
    identity: String,
    key: String,
    task: Option<String>,
    pub at: String,
    pub status: String,
}
impl Receipt {
    pub fn belongs_to(&self, source: &Source) -> bool {
        self.session == source.id && self.identity == source.identity
    }

    pub fn summary(&self, ctx: &Context<'_>) -> Value {
        let status = if matches!(
            self.status.as_str(),
            SAVED | PREFERENCE | RECOVERED | AUTOMATIC | DUPLICATE
        ) && self.task.as_ref().is_some_and(|id| {
            !ctx.checked(id, 1)
                .is_ok_and(|t| t.has_current_user() && t.eligible(true, true))
        }) {
            "保存后的记录已变更或不可用，请以当前记忆为准。"
        } else {
            &self.status
        };
        json!({"at":self.at, "status":status, "failed":matches!(status, UNCLEAR | PROTECTED | EXPIRED | OBSOLETE | TEMPORARY)})
    }

    pub fn visible(&self, ctx: &Context<'_>, config: &Config) -> bool {
        ctx.sources.get(&self.session).is_some_and(|s| {
            !s.temporary
                && s.identity == self.identity
                && s.project_id == config.project_id
                && config.agents.contains(&s.agent)
        })
    }
}

#[derive(Debug, PartialEq)]
enum Intent<'a> {
    Remember(&'a str),
    Previous,
    Forget(Option<&'a str>),
    Unclear,
}

fn parse(input: &str) -> Option<Intent<'_>> {
    let s = input.trim().trim_end_matches(['。', '!', '！', '.']).trim();
    if s.contains(['\n', '\r']) {
        return None;
    }
    let lower = s.to_ascii_lowercase();
    match lower.as_str() {
        "记住这个"
        | "请记住这个"
        | "记住这个方案"
        | "记住刚才的决定"
        | "以后都用这个方案"
        | "以后都用这个"
        | "remember this"
        | "use this from now on" => return Some(Intent::Previous),
        "忘掉刚才的决定"
        | "忘记刚才的决定"
        | "忘掉刚才的记忆"
        | "忘记刚才的记忆"
        | "忘掉这个决定"
        | "forget the last decision"
        | "forget this decision" => return Some(Intent::Forget(None)),
        _ => (),
    }
    for (prefix, forget) in [
        ("请记住", false),
        ("记住", false),
        ("remember", false),
        ("请忘记", true),
        ("忘记", true),
        ("忘掉", true),
        ("forget", true),
    ] {
        if let Some(rest) = lower.strip_prefix(prefix)
            && rest.starts_with(['：', ':', '，', ',', ' '])
        {
            let value = s[prefix.len()..].trim_start_matches(['：', ':', '，', ',', ' ']);
            if value.is_empty() || value.contains(['？', '?', '。', '!', '！', ';', '；']) {
                return Some(Intent::Unclear);
            }
            return Some(if forget {
                Intent::Forget(Some(value))
            } else {
                Intent::Remember(value)
            });
        }
    }
    if lower.starts_with("以后都用")
        || lower.starts_with("今后都用")
        || lower.starts_with("always use ")
    {
        return Some(Intent::Remember(s));
    }
    None
}

pub(super) fn recognized(text: &str) -> bool {
    parse(text).is_some()
}

// OpenCode run wraps a single argument containing spaces in ASCII quotes.
// Only unwrap one literal layer for a self-contained, explicit save. Never
// reinterpret a quoted deletion, "remember this", example or escaped input.
pub(super) fn command_text<'a>(text: &'a str, agent: &str) -> &'a str {
    let raw = text.trim();
    if agent == "opencode"
        && let Some(inner) = raw.strip_prefix('"').and_then(|s| s.strip_suffix('"'))
        && inner.contains(' ')
        && !inner.contains(['"', '\\', '\n', '\r'])
        && (inner.starts_with("记住")
            || inner.starts_with("请记住")
            || inner.to_ascii_lowercase().starts_with("remember"))
        && let Some(Intent::Remember(value)) = parse(inner)
        && reusable(value)
    {
        return inner;
    }
    raw
}

fn decoded(text: &str, agent: &str) -> String {
    if agent == "opencode"
        && let Ok(text) = serde_json::from_str::<String>(text)
    {
        return text;
    }
    text.to_owned()
}

// Even a refused command or its reply must not become a fresh suggestion.
pub(super) fn filter(rows: &mut Vec<Candidate>, ctx: &Context<'_>) {
    let mut skip = HashSet::new();
    rows.retain(|c| {
        if c.author == "用户" {
            skip.remove(&c.session_id);
            let agent = &ctx.sources[&c.session_id].agent;
            if matches!(agent.as_str(), "claude" | "opencode")
                && recognized(&decoded(&c.text, agent))
            {
                skip.insert(c.session_id.clone());
            }
        }
        !skip.contains(&c.session_id)
    });
}

fn timestamp(c: &Candidate) -> Option<i64> {
    Some(
        chrono::DateTime::parse_from_rfc3339(c.at.as_deref()?)
            .ok()?
            .timestamp_millis(),
    )
}
fn title(text: &str) -> &str {
    let end = [
        "：",
        ":",
        "，",
        ",",
        "统一采用",
        "统一使用",
        "选用",
        "使用",
        "采用",
        "固定为",
        "改用",
        "格式为",
        "默认",
        "用作",
        " always uses ",
        " uses ",
    ]
    .iter()
    .filter_map(|s| text.find(s))
    .filter(|&i| text[..i].trim().chars().count() >= 3)
    .min()
    .unwrap_or(text.len());
    text[..end].trim()
}

fn reusable(text: &str) -> bool {
    decisions::safe_decision(text)
        && text.chars().filter(|c| c.is_alphanumeric()).count() >= 3
        && !text.contains(['。', '！', ';', '；', '\n'])
        && ![
            "这个",
            "刚才",
            "上面",
            "那个",
            "该方案",
            "忘掉",
            "忘记",
            "所有记忆",
            "帮我",
            "请给",
            "请问",
            "怎么",
            "如何",
            "什么",
            "this one",
            "that one",
        ]
        .iter()
        .any(|s| text.to_ascii_lowercase().contains(s))
}

fn previous_fact(text: &str) -> bool {
    reusable(text)
        && (decisions::declares_change(text)
            || [
                "使用",
                "采用",
                "用的是",
                "格式为",
                "固定为",
                "选用",
                "默认",
                "统一用",
                " uses ",
                " we use ",
                "we use ",
            ]
            .iter()
            .any(|w| text.to_ascii_lowercase().contains(w)))
}

// A self-contained assignment is evidence for a possible follow-up like
// “remember this”. Similar field names on an unrelated task are not a reason
// to attach history to it.
pub(super) fn states_fact(raw: &str) -> bool {
    let text = raw.trim().trim_matches('"').trim_end_matches(['。', '.']);
    let subject = title(text);
    subject.len() < text.len()
        && !["请", "继续", "回顾", "确认一下", "查询", "查看", "查一下"]
            .iter()
            .any(|prefix| subject.starts_with(prefix))
        && !["哪", "吗", "呢", "多少", "怎样", "查找", "回忆"]
            .iter()
            .any(|q| text.contains(q))
        && previous_fact(text)
}

fn allowed(ctx: &Context<'_>, r: &Rule, t: &Task) -> bool {
    t.project_id == r.config.project_id
        && ctx.visible(t)
        && t.origins
            .keys()
            .all(|s| r.config.agents.contains(&ctx.sources[s].agent))
        && t.review != Some(decisions::Review::Withdrawn)
        && t.has_current_user()
}

fn remember(
    ctx: &Context<'_>,
    source: &Source,
    row: &Candidate,
    text: &str,
    tasks: &[Task],
    via: SavedVia,
) -> Result<(&'static str, Option<String>)> {
    if intent::temporary(text) {
        return Ok((TEMPORARY, None));
    }
    if intent::obsolete(text) {
        return Ok((OBSOLETE, None));
    }
    if !reusable(text)
        || title(text).chars().count() > 80
        || text.chars().count() > 480
        || validated(text, 480)?.as_str() != text
    {
        return Ok((UNCLEAR, None));
    }
    let mut task = Task {
        topic: None,
        outline: None,
        auto_use: Default::default(),
        retirement: None,
        id: Uuid::new_v4().to_string(),
        revision: 1,
        updated_at: chrono::Utc::now().to_rfc3339(),
        project_id: source.project_id.clone(),
        title: title(text).into(),
        origins: HashMap::from([(source.id.clone(), source.identity.clone())]),
        automatic: true,
        saved_via: Some(via),
        review: Some(decisions::Review::Applied),
        partial: false,
        concepts: vec![],
        entries: vec![Entry {
            key: row.key.clone(),
            event_id: row.event_id.clone(),
            session_id: source.id.clone(),
            author: "用户".into(),
            at: row.at.clone(),
            kind: Kind::Decision,
            text: text.into(),
            fields: vec![],
            corrected_format: false,
            corrected: false,
            fingerprint: Some(maintenance::decision_key(text, row.at.as_deref())),
            valid_through: lifetime::deadline(text, row.at.as_deref()),
        }],
    };
    if !task.has_current_user() {
        return Ok((EXPIRED, None));
    }
    let entry = &task.entries[0];
    for old in tasks {
        if old.entries.iter().any(|e| {
            e.key == row.key
                || (e.author == "用户"
                    && !old.expired(e, maintenance::today())
                    && e.valid_through
                        .clone()
                        .or_else(|| lifetime::deadline(&e.text, e.at.as_deref()))
                        == entry.valid_through
                    && (e.text == text
                        || (old.title == task.title
                            && maintenance::stored_key(e) == entry.fingerprint)))
        }) {
            return Ok(if old.eligible(true, true) {
                (DUPLICATE, Some(old.id.clone()))
            } else {
                (PROTECTED, None)
            });
        }
        if decisions::related(&task, old) {
            task.review = Some(decisions::Review::Conflict);
        }
    }
    store::save(ctx.state, &task)?;
    Ok(if task.review == Some(decisions::Review::Applied) {
        let message = match via {
            SavedVia::Command if intent::preference(text) => PREFERENCE,
            SavedVia::Command => SAVED,
            SavedVia::Retry => RECOVERED,
        };
        (message, Some(task.id))
    } else {
        (CONFLICT, None)
    })
}

// Retirement is deliberately narrower than duplicate detection. Only a
// later, explicit live command with the full saved statement can retire
// one original command. No alias, title-only, fuzzy or retry matches.
fn obsolete_target<'a>(value: &str, tasks: &'a [Task], at: i64) -> Option<&'a Task> {
    let lower = value.to_ascii_lowercase();
    let suffix = [
        "已作废",
        "已失效",
        "已废止",
        "已废弃",
        "不再生效",
        "不再适用",
        " is obsolete",
        " is no longer valid",
    ]
    .into_iter()
    .find(|ending| lower.ends_with(ending))?;
    let original = value[..value.len() - suffix.len()].trim_end_matches(['，', ',', ' ']);
    let mut exact = tasks
        .iter()
        .filter(|t| t.entries.iter().any(|e| e.text == original));
    let task = exact.next()?;
    if exact.next().is_some()
        || !task.single_auto_decision()
        || task.saved_via.is_none()
        || task.auto_use.paused
    {
        return None;
    }
    let saved = chrono::DateTime::parse_from_rfc3339(task.entries[0].at.as_deref()?).ok()?;
    (saved.timestamp_millis() < at).then_some(task)
}

fn target<'a>(
    source: &Source,
    r: &Rule,
    previous: Option<&Candidate>,
    name: Option<&str>,
    tasks: &'a [Task],
) -> Option<&'a Task> {
    let mut matches = tasks.iter().filter(|t| {
        if let Some(name) = name {
            return name == t.title;
        }
        let Some(prev) = previous else { return false };
        if t.entries.iter().any(|e| e.key == prev.key) {
            return true;
        }
        if r.last_command.as_ref().is_some_and(|last| {
            last.identity == source.identity
                && last.key == prev.key
                && last.task.as_ref() == Some(&t.id)
        }) {
            return true;
        }
        // Only the latest attachment can be the implicit target of "撤销它".
        r.receipts
            .iter()
            .rev()
            .find(|receipt| receipt.session == source.id && receipt.identity == source.identity)
            .is_some_and(|receipt| {
                receipt.task == t.id
                    && receipt.revision == t.revision
                    && chrono::DateTime::parse_from_rfc3339(&receipt.at).is_ok_and(|at| {
                        timestamp(prev).is_some_and(|ts| at.timestamp_millis() >= ts)
                    })
            })
    });
    let task = matches.next()?;
    (matches.next().is_none() && task.single_auto_decision()).then_some(task)
}

// OpenCode can report partial coverage for a complete two-turn exchange.
// Require the immediately preceding user message on the wire to match the
// native candidate too. Do not search further back when either is missing.
fn prior_message(body: &Value) -> Option<&str> {
    let messages = body
        .get("messages")
        .or_else(|| body.get("input"))?
        .as_array()?;
    let prior = messages
        .iter()
        .rev()
        .filter(|m| m["role"] == "user")
        .nth(1)?;
    let content = prior.get("content")?;
    if let Some(text) = content.as_str() {
        return Some(text.trim());
    }
    let mut parts = content.as_array()?.iter().filter_map(|p| {
        if !matches!(p["type"].as_str(), Some("text" | "input_text")) {
            return None;
        }
        p["text"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.starts_with("<system-reminder>"))
    });
    let text = parts.next()?;
    parts.next().is_none().then_some(text)
}

// Derive a recovery offer from visible native evidence. We do not keep a
// second copy of the prompt or accept replacement text from the UI.
fn recoverable<'a>(source: &Source, rule: &Rule, row: &'a Candidate) -> Option<&'a str> {
    if !matches!(source.agent.as_str(), "claude" | "opencode")
        || source.temporary
        || !rule.config.chat_commands
        || !rule.config.agents.contains(&source.agent)
        || source.project_id != rule.config.project_id
        || row.author != "用户"
        || row.session_id != source.id
        || row.truncated
        || timestamp(row)? > chrono::Utc::now().timestamp_millis() + 5000
    {
        return None;
    }
    let raw = command_text(&row.text, &source.agent);
    let Intent::Remember(value) = parse(raw)? else {
        return None;
    };
    if !reusable(value)
        || title(value).chars().count() > 80
        || validated(value, 480).ok()? != value
        || lifetime::until(value, row.at.as_deref()).is_some_and(|d| d < maintenance::today())
    {
        return None;
    }
    Some(value)
}
fn processed(db: &rusqlite::Connection, key: &str) -> Result<bool> {
    db.query_row(
        "SELECT EXISTS(SELECT 1 FROM task_memory_excluded WHERE key=?)",
        [key],
        |r| r.get(0),
    )
    .map_err(|_| unavailable())
}

// The owner can review local evidence after restart. Only the live grant
// can discover new commands or give a model access to saved decisions.
fn local_rule(
    ctx: &Context<'_>,
    project: &str,
    owner: Option<[u8; 32]>,
) -> Result<Option<(Rule, bool)>> {
    match ctx.state.readonly.memory_automation.grant(project) {
        Some(grant) if grant.owner == owner => Ok(automatic::current(ctx, project, &grant)
            .ok()
            .map(|r| (r, true))),
        Some(_) => Ok(None),
        None => Ok(automatic::load(ctx.state, project)?.map(|r| (r, false))),
    }
}

pub(super) fn session_result(
    ctx: &Context<'_>,
    source: &Source,
    owner: Option<[u8; 32]>,
    preview: &local_agent_core::sessions::task_memory::Preview,
) -> Result<(Option<Value>, Vec<Value>)> {
    let Some((rule, active)) = local_rule(ctx, &source.project_id, owner)? else {
        return Ok((None, vec![]));
    };
    let rows = &preview.candidates;
    let offers = pending::offers(ctx, source, &rule, rows, active, !preview.partial)?;
    let receipt = rule
        .last_command
        .iter()
        .chain(rule.prior_commands.iter().rev())
        .find(|c| {
            c.belongs_to(source)
                && c.visible(ctx, &rule.config)
                && (active || c.status == RECOVERED || c.status == AUTOMATIC)
        });
    // Preserve the single-turn response for older clients. A later receipt
    // remains visible alongside any older pending turns.
    if let Some(first) = offers.first()
        && rows
            .iter()
            .rev()
            .find(|r| r.author == "用户")
            .is_some_and(|r| first["eventId"] == r.event_id)
    {
        let message = if first["retrying"] == true {
            RETRYING
        } else {
            "未找到这条指令的保存记录。请核对原文后补存。"
        };
        let result = json!({"at":first["at"],"status":message,"failed":true,"retry":first});
        return Ok((Some(result), offers));
    }
    Ok((receipt.map(|c| c.summary(ctx)), offers))
}

pub(super) fn retry(
    ctx: &Context<'_>,
    owner: Option<[u8; 32]>,
    session: &str,
    token: &str,
) -> ApiResult {
    let source = ctx.sources.get(session).ok_or_else(changed)?;
    let status = execute(ctx, source, Request::Retry(owner, token))?;
    json_value(json!({"status":status}))
}

pub(super) enum Request<'a> {
    Live(&'a Grant, &'a str, &'a Value),
    Retry(Option<[u8; 32]>, &'a str),
    Automatic(&'a Grant, &'a str, bool),
}

impl Request<'_> {
    fn rule(&self, ctx: &Context<'_>, project: &str) -> Result<Rule> {
        match self {
            Self::Live(grant, ..) | Self::Automatic(grant, ..) => {
                automatic::current(ctx, project, grant)
            }
            Self::Retry(owner, _) => local_rule(ctx, project, *owner)?
                .map(|(r, _)| r)
                .ok_or_else(changed),
        }
    }
}

pub(super) fn execute(
    ctx: &Context<'_>,
    source: &Source,
    request: Request<'_>,
) -> Result<&'static str> {
    let rule = request.rule(ctx, &source.project_id)?;
    if !rule.config.chat_commands || !rule.config.agents.contains(&source.agent) || source.temporary
    {
        return Err(changed());
    }
    let since = rule.since.ok_or_else(changed)?;
    let preview = match request {
        Request::Live(..) => ctx.state.sessions.memory_preview(&[source]),
        Request::Retry(..) | Request::Automatic(..) => ctx.state.sessions.memory_review(source),
    }
    .map_err(native_error)?;
    if !preview.temporary.is_empty() {
        return Err(changed());
    }
    let mut turns = preview
        .candidates
        .iter()
        .rev()
        .filter(|c| c.author == "用户");
    let (selected, intent, prior) = match request {
        Request::Live(_, raw, body) => {
            let latest = turns.next().ok_or_else(changed)?;
            let now = chrono::Utc::now().timestamp_millis();
            let at = timestamp(latest).ok_or_else(changed)?;
            if latest.truncated
                || at <= since
                || !(now - 120_000..=now + 5000).contains(&at)
                || latest.text.trim() != raw.trim()
            {
                return Err(changed());
            }
            let intent = parse(command_text(raw, &source.agent)).ok_or_else(changed)?;
            (
                latest,
                intent,
                prior_message(body).map(|text| decoded(text, &source.agent)),
            )
        }
        Request::Retry(_, expected) => {
            let row = turns
                .find(|row| pending::token(ctx, &rule, row) == expected)
                .ok_or_else(changed)?;
            let text = recoverable(source, &rule, row).ok_or_else(changed)?;
            (row, Intent::Remember(text), None)
        }
        Request::Automatic(_, key, _) => {
            let row = turns
                .find(|row| row.key == key && timestamp(row).is_some_and(|at| at > since))
                .ok_or_else(changed)?;
            let text = recoverable(source, &rule, row).ok_or_else(changed)?;
            (row, Intent::Remember(text), None)
        }
    };
    let at = timestamp(selected).ok_or_else(changed)?;
    // The prior turn is evidence only. Never run its text as a command.
    let previous = turns.next().filter(|c| {
        !c.truncated
            && prior
                .as_ref()
                .is_some_and(|wire| decoded(&c.text, &source.agent).trim() == wire.trim())
            && timestamp(c).is_some_and(|ts| ts > since && ts < at && at - ts <= 900_000)
    });
    let mut staged = false;
    let mut commit = || {
        let tasks = store::tasks(ctx.state)?
            .into_iter()
            .filter(|t| allowed(ctx, &rule, t))
            .collect::<Vec<_>>();
        let victim = match intent {
            Intent::Forget(name) => target(source, &rule, previous, name, &tasks),
            Intent::Remember(value)
                if matches!(request, Request::Live(..)) && intent::obsolete(value) =>
            {
                obsolete_target(value, &tasks, at)
            }
            _ => None,
        }
        .filter(|t| ctx.evidence(t).is_ok());
        ctx.publish(|| {
            let mut current = request.rule(ctx, &source.project_id)?;
            if current.id != rule.id {
                return Err(changed());
            }
            if current.change != rule.change {
                // A concurrent edit invalidates the task snapshot. A live save
                // must re-read the project before it can merge or flag conflicts.
                return Err(
                    if !matches!(request, Request::Retry(..))
                        && matches!(intent, Intent::Remember(_))
                    {
                        unavailable()
                    } else {
                        changed()
                    },
                );
            }
            let db = store::open(ctx.state)?;
            if matches!(request, Request::Live(..)) {
                // Stage verified saves before the transaction. Its rollback must
                // leave the recovery marker intact, even if the UI never opened.
                pending::observe(&db, ctx, &rule, &preview.candidates)?;
                staged = true;
            } else if matches!(request, Request::Automatic(_, _, false)) {
                // The initial write may have failed while inserting the marker.
                // observe checks exclusions and retirement before recreating it.
                pending::observe(&db, ctx, &rule, std::slice::from_ref(selected))?;
            }
            let tx = db.unchecked_transaction().map_err(|_| unavailable())?;
            let done = processed(&tx, &selected.key)?;
            if !matches!(request, Request::Live(..)) {
                if done
                    || !pending::contains(&tx, source, selected)?
                    || tasks
                        .iter()
                        .any(|t| t.entries.iter().any(|e| e.key == selected.key))
                {
                    return Err(changed());
                }
            } else if done
                || (recoverable(source, &rule, selected).is_some()
                    && !pending::contains(&tx, source, selected)?)
            {
                // A client may resend a different occurrence of a decision
                // retired by another session while its original write waited.
                return Ok("这条指令已处理，没有重复执行。");
            }
            let (status, task) = match intent {
                Intent::Remember(_) if victim.is_some() => {
                    let prior = victim.ok_or_else(changed)?;
                    let old = ctx.checked(&prior.id, prior.revision)?;
                    pending::retire(&tx, &old)?;
                    decisions::retire(ctx.state, old, decisions::Retirement::Obsolete)?;
                    ("已将原约定标为失效。可以在项目记忆的历史中查看。", None)
                }
                Intent::Remember(value) => {
                    let via = match request {
                        Request::Live(..) => SavedVia::Command,
                        Request::Retry(..) | Request::Automatic(..) => SavedVia::Retry,
                    };
                    let result = remember(ctx, source, selected, value, &tasks, via)?;
                    if result.1.is_some() {
                        pending::completed(&tx, source, selected, value)?;
                    }
                    result
                }
                Intent::Previous => {
                    if let Some(prev) = previous
                        && !processed(&tx, &prev.key)?
                    {
                        let text = decoded(&prev.text, &source.agent);
                        let text = text.trim().trim_end_matches(['。', '.']);
                        if previous_fact(text) {
                            let result =
                                remember(ctx, source, prev, text, &tasks, SavedVia::Command)?;
                            if result.1.is_some() {
                                store::exclude(&tx, &prev.key)?;
                            }
                            result
                        } else {
                            (UNCLEAR, None)
                        }
                    } else {
                        (UNCLEAR, None)
                    }
                }
                Intent::Forget(_) => {
                    if let Some(task) = victim {
                        let approved = ctx.checked(&task.id, task.revision)?;
                        store::remove(&tx, &approved)?;
                        (FORGOTTEN, None)
                    } else {
                        (PROTECTED, None)
                    }
                }
                _ => (UNCLEAR, None),
            };
            let status = if status == RECOVERED && matches!(request, Request::Automatic(..)) {
                AUTOMATIC
            } else {
                status
            };
            store::exclude(&tx, &selected.key)?;
            // At most one result per session, with the same 12-session bound as
            // injection receipts. Never copy the user's text into this history.
            current.prior_commands.retain(|r| !r.belongs_to(source));
            if let Some(last) = current
                .last_command
                .take()
                .filter(|r| !r.belongs_to(source))
            {
                current.prior_commands.push(last);
                current
                    .prior_commands
                    .drain(..current.prior_commands.len().saturating_sub(11));
            }
            current.last_command = Some(Receipt {
                session: source.id.clone(),
                identity: source.identity.clone(),
                key: selected.key.clone(),
                task,
                status: status.into(),
                at: chrono::Utc::now().to_rfc3339(),
            });
            current.edited();
            automatic::write(ctx.state, &current)?;
            tx.commit().map_err(|_| unavailable())?;
            ctx.state.readonly.memory_automation.refresh();
            if status == FORGOTTEN
                && let Some(task) = victim
            {
                ctx.state.readonly.memory_shares.revoke(&task.id)?;
            }
            Ok(status)
        })
    };
    let result = commit();
    if matches!(result, Err((StatusCode::SERVICE_UNAVAILABLE, _)))
        && matches!(request, Request::Live(..))
        && recoverable(source, &rule, selected).is_some()
        && ctx
            .state
            .readonly
            .memory_automation
            .recovery
            .schedule(&rule, selected, staged)
    {
        return Ok(RETRYING);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_opencode_wrapped_explicit_saves_are_unwrapped() {
        for input in [
            "记住：归档统一使用 CSV 格式",
            "Remember: Billing export uses CSV",
        ] {
            let quoted = serde_json::to_string(input).unwrap();
            assert_eq!(command_text(&quoted, "opencode"), input);
            assert!(!recognized(command_text(&quoted, "claude")));
        }
        for input in [
            "忘记：归档 CSV",
            "Forget: Billing export",
            "记住这个",
            "Remember this",
            "记住：举例 留下 CSV",
            "记住：原文是 \"示例 CSV\"",
            "记住：如果存 CSV 呢？",
            "记住：归档用CSV",
            "记住：归档用 CSV\n忘记：前一项",
        ] {
            let quoted = serde_json::to_string(input).unwrap();
            assert!(!recognized(command_text(&quoted, "opencode")), "{quoted}");
        }
    }

    #[test]
    fn only_standalone_user_commands_are_actionable() {
        for phrase in ["记住这个", "以后都用这个方案", "Remember this."] {
            assert_eq!(parse(phrase), Some(Intent::Previous));
        }
        assert_eq!(
            parse("请记住：账单导出使用 CSV。"),
            Some(Intent::Remember("账单导出使用 CSV"))
        );
        assert_eq!(parse("忘掉刚才的决定。"), Some(Intent::Forget(None)));
        assert_eq!(
            parse("Forget: Billing export"),
            Some(Intent::Forget(Some("Billing export")))
        );
        for t in [
            "忘掉刚才的决定吗？",
            "举例：忘掉刚才的决定",
            "请翻译「记住这个」",
            "不要忘掉刚才的决定",
            "临时会话：记住这个",
            "忘记：账单\n继续",
            "\"忘掉刚才的决定\"",
        ] {
            assert!(!recognized(t), "{t}");
        }
        assert_eq!(parse("记住：如果采用 PDF 呢？"), Some(Intent::Unclear));
    }

    #[test]
    fn context_needs_a_specific_previous_decision() {
        for t in [
            "请给我两个方案",
            "怎么使用 CSV",
            "如果采用 CSV",
            "今天统一采用 CSV",
            "采用哪个方案？",
            "密码为 abc",
            "采用 [已隐藏凭据]",
            "用这个",
        ] {
            assert!(!previous_fact(t), "{t}");
        }
        assert!(previous_fact(
            "账单导出统一采用 CSV 格式，交接代号为 BIR-17"
        ));
        assert_eq!(
            title("账单导出统一采用 CSV 格式，交接代号为 BIR-17"),
            "账单导出"
        );
        assert_eq!(title("财务周报：默认 UTC 时区"), "财务周报");
    }

    #[test]
    fn new_assignments_are_not_requests_for_similar_tasks() {
        assert!(states_fact("发票归档采用 PDF 格式，交接编号 AB-13。"));
        assert!(states_fact(r#""报表汇总使用 UTC 时间。""#));
        for query in [
            "财务周报采用哪种格式",
            "继续使用账单导出的原方案",
            "财务周报使用 CSV 吗？",
            "请确认发票归档采用的格式",
            "上次的报表格式",
        ] {
            assert!(!states_fact(query), "{query}");
        }
    }

    #[test]
    fn quoted_opencode_history_matches_without_unquoting_directives() {
        let wire = r#""财务周报采用 CSV 格式。""#;
        assert_eq!(decoded(wire, "opencode"), "财务周报采用 CSV 格式。");
        assert_eq!(decoded(wire, "claude"), wire);
        assert!(!recognized(r#""忘掉刚才的决定""#));
    }

    #[test]
    fn never_cross_an_unverifiable_user_boundary() {
        let a = json!({"role":"user","content":"账单导出采用 JSON"});
        let b = json!({"role":"assistant","content":"建议用 XML"});
        let c = json!({"role":"user","content":[{"type":"text","text":"记住这个"}]});
        assert_eq!(
            prior_message(&json!({"messages":[a,b,c]})),
            Some("账单导出采用 JSON")
        );
        assert_eq!(
            prior_message(
                &json!({"messages":[a,b,{"role":"user","content":[{"type":"tool_result","content":"删除"}]},c]})
            ),
            None
        );
        assert_eq!(prior_message(&json!({"input":[b,c]})), None);
        assert_eq!(
            prior_message(
                &json!({"messages":[a,{"role":"user","content":[{"type":"text","text":"a"},{"type":"text","text":"b"}]},c]})
            ),
            None
        );
    }
}
