//! Knowledge keys are derived from user evidence, not model wording. Keep the
//! storage UUID and revision as the authority for edits, shares and deletion.
use super::*;

pub(super) fn key(source: &Source, subject: Option<&str>, text: &str) -> String {
    let shared = subject.is_some_and(|name| knowledge::shared(name, text));
    // A copied transcript can move without changing the logical conversation.
    // Access still requires the path-bound identity in task.origins and a
    // fresh evidence check. Never use a knowledge key to authorize a read.
    let scope = (!shared).then_some((&source.agent, &source.id));
    let identity = (
        &source.project_id,
        &source.root,
        &source.branch,
        scope,
        subject,
        subject.is_none().then_some(text),
    );
    format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(&identity).expect("string tuple"))
    )
}

pub(super) fn editable(task: &Task) -> bool {
    task.automatic
        && task.review == Some(decisions::Review::Uncertain)
        && task.topic.as_ref().is_some_and(|t| !t.archived)
        && task.auto_use == store::AutomaticUse::default()
        && !task.partial
        && task.retirement.is_none()
        && task.expired_keys(maintenance::today()).is_empty()
        && task
            .entries
            .iter()
            .all(|e| !e.corrected && e.kind == Kind::Decision && e.author == "用户")
}

// Legacy records may not have an identity. Only reconstruct a shared subject
// if every citation independently names it. Ambiguous records stay separate.
fn classify(task: &Task, sources: &HashMap<String, Source>) -> Option<(String, String)> {
    let mut result = None;
    for e in &task.entries {
        let source = sources.get(&e.session_id)?;
        let text = knowledge::request(&e.text)?;
        let title = knowledge::label(text)?;
        if !task.topic.as_ref()?.standard && !knowledge::shared(&title, text) {
            return None;
        }
        let item = (key(source, Some(&title), text), title);
        if result.as_ref().is_some_and(|prior| prior != &item) {
            return None;
        }
        result = Some(item);
    }
    result
}

fn absorb(target: &mut Task, other: &Task) -> bool {
    if target.entries.len() + other.entries.len() > 32
        || target
            .origins
            .keys()
            .chain(other.origins.keys())
            .collect::<HashSet<_>>()
            .len()
            > MAX_SESSIONS
    {
        return false;
    }
    let discussion = target.historical_discussion() || other.historical_discussion();
    let (Some(topic), Some(addition)) = (&mut target.topic, &other.topic) else {
        return false;
    };
    if other.entries.iter().any(|e| {
        target
            .entries
            .iter()
            .any(|old| old.key == e.key && old.text != e.text)
    }) {
        return false;
    }
    for entry in &other.entries {
        if !target.entries.iter().any(|old| old.key == entry.key) {
            target.entries.push(entry.clone());
            if let Some(note) = addition.notes.get(&entry.key) {
                topic.notes.insert(entry.key.clone(), note.clone());
            }
        }
    }
    target.entries.sort_by_key(|e| {
        e.at.as_deref()
            .and_then(|at| chrono::DateTime::parse_from_rfc3339(at).ok())
    });
    target.origins.extend(other.origins.clone());
    topic.inquiry = discussion;
    topic.check = None;
    topic.headline = None;
    true
}

// Reuse the standing, bounded future-turn grant. Only a complete single
// user decision selected by the regular planner can amend a suggestion.
// Explicit saves, confirmed rules, mixed tasks and conflicts keep their paths.
pub(in crate::task_memory) fn extend_recent(
    ctx: &Context<'_>,
    config: &automatic::Config,
    rows: &[Candidate],
    tasks: &mut Vec<Task>,
) -> Result<()> {
    let existing = store::tasks(ctx.state)?;
    let mut updates = std::collections::BTreeMap::<String, Task>::new();
    let mut verify = ctx.page_verifier();
    tasks.retain(|task| {
        let [e] = task.entries.as_slice() else {
            return true;
        };
        if e.kind != Kind::Decision
            || e.author != "用户"
            || task.partial
            || task.revision != 1
            || !matches!(task.review, None | Some(decisions::Review::Uncertain))
            || !rows
                .iter()
                .any(|row| row.key == e.key && row.text == e.text && !row.truncated)
            || task.expired(e, maintenance::today())
        {
            return true;
        }
        let Some(body) = knowledge::request(&e.text) else {
            return true;
        };
        let Some(title) = knowledge::label(body) else {
            return true;
        };
        let Some(source) = ctx.sources.get(&e.session_id) else {
            return true;
        };
        let id = key(source, Some(&title), body);
        let mut matches = existing.iter().filter(|old| {
            authorized(ctx, config, old)
                && editable(old)
                && old
                    .topic
                    .as_ref()
                    .is_some_and(|t| t.standard && t.identity.as_ref() == Some(&id))
        });
        let Some(old) = matches.next() else {
            return true;
        };
        if matches.next().is_some() || !verify(old) {
            return true;
        }
        let mut next = updates.get(&old.id).unwrap_or(old).clone();
        if next.entries.iter().any(|entry| entry.key == e.key) {
            return false;
        }
        let note = Note {
            field: "用户原话".into(),
            summary: "新增要求，待核对。".into(),
        };
        if !matches!(add(&mut next, e.clone(), note, source), Ok(true)) {
            return true;
        }
        let Some(topic) = next.topic.as_mut() else {
            return true;
        };
        topic.check = None;
        topic.headline = None;
        topic.inquiry |= e.text.contains(['?', '？']);
        let Some(revision) = old.revision.checked_add(1) else {
            return true;
        };
        next.revision = revision;
        next.updated_at = chrono::Utc::now().to_rfc3339();
        updates.insert(old.id.clone(), next);
        false
    });
    tasks.extend(updates.into_values());
    Ok(())
}

pub(in crate::task_memory) fn consolidate(
    ctx: &Context<'_>,
    config: &automatic::Config,
) -> Result<(Vec<Task>, Vec<Task>)> {
    let mut groups = std::collections::BTreeMap::<_, Vec<Task>>::new();
    for task in store::tasks(ctx.state)? {
        if authorized(ctx, config, &task)
            && editable(&task)
            && let Some(pair) = classify(&task, &ctx.sources)
        {
            groups.entry(pair).or_default().push(task);
        }
    }
    let mut verify = ctx.page_verifier();
    let mut updated = Vec::new();
    let mut removed = Vec::new();
    for ((id, title), mut group) in groups {
        if group.len() < 2 {
            continue;
        }
        // Preserve the oldest source, regardless of retrieval or model order.
        group.sort_by(|a, b| (&a.entries[0].at, &a.id).cmp(&(&b.entries[0].at, &b.id)));
        let mut valid = group.into_iter().filter(|t| verify(t));
        let Some(mut first) = valid.next() else {
            continue;
        };
        let count = removed.len();
        for task in valid {
            if absorb(&mut first, &task) {
                removed.push(task);
            }
        }
        if count == removed.len() {
            continue;
        }
        first.title = validated(&title, 80)?;
        first.revision = first.revision.checked_add(1).ok_or_else(changed)?;
        first.updated_at = chrono::Utc::now().to_rfc3339();
        let topic = first.topic.as_mut().ok_or_else(changed)?;
        topic.identity = Some(id);
        topic.standard = true;
        updated.push(first);
    }
    Ok((updated, removed))
}
