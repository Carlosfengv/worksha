//! Rebuild only the exact calculation sent for this native turn. A receipt
//! describes a request, not proof that the model answered or followed it.
use super::{Formula, calculate, compare, note};
use crate::task_memory::{Context, Source, Task, automatic, history};
use local_agent_core::sessions::task_memory::ReviewMessage;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

pub(in crate::task_memory::injection) fn seal(
    grant: &str,
    identity: &str,
    raw: &str,
    note: &str,
) -> String {
    let mut digest = Sha256::new();
    for field in [
        "answer-v1",
        grant,
        identity,
        raw.trim().trim_matches('"').trim(),
        note,
    ] {
        digest.update((field.len() as u64).to_be_bytes());
        digest.update(field);
    }
    format!("{:x}", digest.finalize())
}

pub(in crate::task_memory) fn check(
    ctx: &Context<'_>,
    source: &Source,
    rule: &automatic::Rule,
    receipt: &automatic::Receipt,
    task: &Task,
    messages: &[ReviewMessage],
) -> Option<Value> {
    if !rule.config.agents.contains(&source.agent)
        || !rule.config.recipients.contains(&receipt.version)
        || receipt.identity != source.identity
        || receipt.session != source.id
        || !receipt.reason.is_some_and(|r| super::related(task, r))
    {
        return None;
    }
    let formula = history::formula(ctx, rule, task)?;
    let mut result = review(&formula, &rule.id, receipt, messages)?;
    result["sources"] = Value::Array(history::formula_refs(task)?);
    Some(result)
}

pub(in crate::task_memory::injection) enum Answer<'a> {
    Pending,
    Ambiguous,
    Single(&'a ReviewMessage),
}

pub(in crate::task_memory::injection) fn turn<'a>(
    receipt: &automatic::Receipt,
    messages: &'a [ReviewMessage],
) -> Option<(&'a ReviewMessage, Answer<'a>)> {
    let sent = chrono::DateTime::parse_from_rfc3339(&receipt.at).ok()?;
    // Native timestamps precede routing. Never search past a different
    // question for a matching string, even on a retry of an earlier prompt.
    let mut questions = messages.iter().enumerate().filter(|(_, m)| m.user).rev();
    let (pos, question) = questions.find(|(_, m)| {
        m.at.as_deref()
            .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
            .is_none_or(|t| t <= sent)
    })?;
    let time = chrono::DateTime::parse_from_rfc3339(question.at.as_deref()?).ok()?;
    if sent - time > chrono::Duration::minutes(5)
        || matches!(question.turn.as_str(), "" | "unknown")
        || messages
            .iter()
            .filter(|m| m.user && m.turn == question.turn)
            .count()
            != 1
        || questions.any(|(_, m)| m.at == question.at)
    {
        return None;
    }
    let rest = &messages[pos + 1..];
    let end = rest.iter().position(|m| m.user).unwrap_or(rest.len());
    let answer = match &rest[..end] {
        [] if rest.is_empty() => Answer::Pending,
        [answer]
            if answer.turn == question.turn
                && answer
                    .at
                    .as_deref()
                    .and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok())
                    .is_some_and(|t| t >= time) =>
        {
            Answer::Single(answer)
        }
        _ => Answer::Ambiguous,
    };
    Some((question, answer))
}

fn review(
    formula: &Formula,
    grant: &str,
    receipt: &automatic::Receipt,
    messages: &[ReviewMessage],
) -> Option<Value> {
    let (question, answer) = turn(receipt, messages)?;
    let raw = question.text.as_deref()?;
    let calculation = calculate(formula, raw);
    let proof = seal(grant, &receipt.identity, raw, &note(&calculation.result)?);
    if receipt.calculation.as_ref()? != &proof {
        return None;
    }
    let mut result = json!({
        "questionEventId":question.event,
        "lines":calculation.result.lines().collect::<Vec<_>>(),
        "status":"unknown",
    });
    match answer {
        Answer::Pending => result["status"] = json!("pending"),
        Answer::Single(answer) => {
            result["answerEventId"] = json!(answer.event);
            if let Some(text) = &answer.text {
                compare::apply(formula, &calculation.facts, text, &mut result);
            }
        }
        Answer::Ambiguous => {}
    }
    Some(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(turn: &str, user: bool, second: u8, text: &str) -> ReviewMessage {
        ReviewMessage {
            turn: turn.into(),
            event: format!("e{second}"),
            user,
            text: Some(text.into()),
            at: Some(format!("2026-12-21T05:00:{second:02}Z")),
        }
    }

    #[test]
    fn receipts_bind_the_turn_and_exact_proof_not_the_latest_answer() {
        let f = Formula::Sidebar(super::super::tests::example());
        let q = "手机收起，5 条未读通知。请不要复述 PRIVATE_QUESTION。";
        let marker = seal(
            "grant",
            "source",
            &format!("\"{q}\""),
            &super::super::render(&f, q).unwrap(),
        );
        let receipt: automatic::Receipt = serde_json::from_value(json!({
            "session":"s","identity":"source","revision":2,"version":"v","task":"t",
            "at":"2026-12-21T05:00:02Z","calculation":marker
        }))
        .unwrap();
        let wire = serde_json::to_string(&receipt).unwrap();
        assert!(!wire.contains("PRIVATE") && !wire.contains("Chip"));
        let mut messages = vec![message("one", true, 1, q)];
        let read = |items: &[ReviewMessage]| review(&f, "grant", &receipt, items).unwrap();
        assert_eq!(read(&messages)["status"], "pending");
        messages.push(message("one", false, 3, "1. Bell.count=5 PRIVATE_ANSWER"));
        messages.push(message("two", true, 4, q));
        messages.push(message("two", false, 5, "1. Chip.value=5"));
        let result = read(&messages);
        assert_eq!(result["status"], "conflict");
        assert_eq!(result["questionEventId"], "e1");
        assert_eq!(result["answerEventId"], "e3");
        assert!(!result.to_string().contains("PRIVATE"));
        assert!(review(&f, "other", &receipt, &messages).is_none());
        assert!(review(&Formula::Layout(23), "grant", &receipt, &messages).is_none());
        messages[1].text = None;
        assert_eq!(read(&messages)["status"], "unknown");
        messages.remove(1);
        assert_eq!(read(&messages)["status"], "unknown");
        messages.insert(1, message("other", false, 3, "1. Bell.count=5"));
        assert!(read(&messages)["answerEventId"].is_null());
        messages[0].text = Some("another request".into());
        assert!(review(&f, "grant", &receipt, &messages).is_none());
    }
}
