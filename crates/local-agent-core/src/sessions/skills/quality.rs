//! Deterministic checks over authorized observation facts. A missing result,
//! a hidden path or an unmeasured budget cannot certify a successful outcome.
use super::{Hit, SkillQuery, Turns, invocation, skill_id, skill_name};
use crate::{plugin::platform::*, projects::hash};
use SkillVerdict::{Fail, Pass, Unknown};
use std::collections::{BTreeMap, HashMap};

#[cfg(test)]
mod tests;

fn digest(value: impl serde::Serialize) -> String {
    hash(&serde_json::to_string(&value).expect("scalar skill facts"))
}

fn record(counts: &mut SkillCounts, verdict: SkillVerdict) {
    match verdict {
        Pass => counts.pass += 1,
        Fail => counts.fail += 1,
        Unknown => counts.unknown += 1,
    }
}
pub(super) fn counts(hits: &[Hit<'_>]) -> SkillCounts {
    let mut counts = SkillCounts::default();
    for hit in hits {
        if let Some(verdict) = hit.verdict {
            record(&mut counts, verdict);
        }
    }
    counts
}

fn limit(value: Option<u128>, max: u32, complete: bool, unit: &str) -> (SkillVerdict, String) {
    let Some(n) = value else {
        return (Unknown, format!("缺少读数，上限 {max} {unit}"));
    };
    let verdict = if n > u128::from(max) {
        Fail
    } else if complete {
        Pass
    } else {
        Unknown
    };
    (
        verdict,
        format!(
            "{}{} / {max} {unit}",
            if complete { "" } else { "部分用量 ≥ " },
            n
        ),
    )
}

fn checks(
    call: &SkillInvocation,
    details: &SkillDetails,
    chars: Option<usize>,
    rules: &SkillRules,
    complete: bool,
) -> Vec<SkillCheck> {
    use SkillCheckKind::*;
    let mut checks = vec![];
    let mut add = |kind, verdict, evidence: String| {
        checks.push(SkillCheck {
            kind,
            verdict,
            evidence,
        })
    };
    let (execution, label) = match call.result {
        SkillResult::Error => (Unknown, "工具报错，无法核验交付"),
        SkillResult::Unknown => (Unknown, "缺少明确回执"),
        SkillResult::Observed => (Unknown, "仅确认注入或读取，执行结果未知"),
        SkillResult::Returned => (Pass, "工具已返回"),
    };
    add(Execution, execution, label.into());
    let reply = details.reply.as_ref();
    let files = call
        .file_events
        .iter()
        .filter(|f| f.operation != "delete")
        .collect::<Vec<_>>();
    let has_file = !files.is_empty();
    let requires_file = matches!(rules.output, ExpectedOutput::File | ExpectedOutput::Both);
    let output = match rules.output {
        ExpectedOutput::Any => reply.is_some() || has_file,
        ExpectedOutput::Reply => reply.is_some(),
        ExpectedOutput::File => has_file,
        ExpectedOutput::Both => reply.is_some() && has_file,
    };
    let output_known = complete
        && call.turn_id.is_some()
        && matches!(call.result, SkillResult::Returned | SkillResult::Observed)
        && !call.truncated
        && (!requires_file || call.file_count.is_some());
    let status = if output {
        Pass
    } else if output_known && (has_file || reply.is_some()) {
        Fail
    } else {
        Unknown
    };
    let expected = match rules.output {
        ExpectedOutput::Any => "回复或写入",
        ExpectedOutput::File => "写入",
        ExpectedOutput::Reply => "回复",
        ExpectedOutput::Both => "回复及写入",
    };
    add(
        Output,
        status,
        format!(
            "要求{expected} · {}回复，{}写入",
            if reply.is_some() { "有" } else { "未确认" },
            if has_file { "有" } else { "未确认" }
        ),
    );
    if let Some(suffix) = &rules.file_suffix {
        let found = files.iter().any(|file| file.path.ends_with(suffix));
        add(
            Filename,
            if found {
                Pass
            } else if output_known && call.file_count.is_some() && (has_file || reply.is_some()) {
                Fail
            } else {
                Unknown
            },
            format!("要求文件名以 {suffix} 结尾"),
        );
    }
    if let Some(min) = rules.min_reply_chars {
        let verdict = chars.map_or(
            if output_known && has_file {
                Fail
            } else {
                Unknown
            },
            |n| if n >= min as usize { Pass } else { Fail },
        );
        add(
            ReplyLength,
            verdict,
            format!(
                "{} / 至少 {min} 字符",
                chars.map_or_else(|| "未确认回复".into(), |n| n.to_string())
            ),
        );
    }
    // A delivery can be shared. Even a sole contributor's role is unknown
    // until the user explicitly evaluates that observation.
    if rules.acceptance != SkillAcceptance::Evidence {
        let direct = rules.acceptance == SkillAcceptance::Direct;
        let (verdict, label) = match details.contribution.feedback.as_ref().map(|f| f.rating) {
            Some(SkillRating::Direct) => (Pass, "直接采纳"),
            Some(SkillRating::Modified) if direct => (Fail, "修改后采纳，规则要求直接采纳"),
            Some(SkillRating::Modified) => (Pass, "修改后采纳"),
            Some(SkillRating::Rejected) => (Fail, "未采纳"),
            Some(SkillRating::Unsure) => (Unknown, "本次贡献尚不确定"),
            None => (Unknown, "尚未评价本次 Skill 贡献"),
        };
        add(Feedback, verdict, label.into());
    }
    if let Some(max) = rules.max_turn_tokens {
        let (status, label) = limit(
            details.turn_tokens.as_deref().and_then(|n| n.parse().ok()),
            max,
            details.measured_responses == details.turn_responses,
            "Token",
        );
        add(TurnTokens, status, label);
    }
    if let Some(max) = rules.max_duration_ms {
        let (status, label) = limit(call.duration_ms.map(u128::from), max, true, "ms");
        add(Duration, status, label);
    }
    checks
}

fn rule_verdict(result: SkillResult, checks: &[SkillCheck]) -> SkillVerdict {
    // Tool reliability is reported independently. For Codex only evaluate
    // the delivery rules, never certify execution from an instruction read.
    if matches!(result, SkillResult::Unknown | SkillResult::Error) {
        return Unknown;
    }
    let mut verdict = Pass;
    for check in checks
        .iter()
        .filter(|c| c.kind != SkillCheckKind::Execution)
    {
        match check.verdict {
            Fail => return Fail,
            Unknown => verdict = Unknown,
            Pass => {}
        }
    }
    verdict
}

fn sample(call: &SkillInvocation, d: &SkillDetails, a: &SkillAssessment) -> Option<SkillSample> {
    let case = a.sample.as_ref()?;
    let version = a.version.clone()?;
    let target_id = d.contribution.target_id.clone();
    let group = digest((
        &case.scenario,
        &case.environment,
        &call.agent,
        &call.product_id,
        &d.profile,
        &call.model,
    ));
    let comparable = call
        .model
        .as_ref()
        .is_some_and(|m| !m.trim().is_empty() && !m.trim().eq_ignore_ascii_case("unknown"))
        && call.turn_id.is_some();
    Some(SkillSample {
        target_id: target_id.clone(),
        session_id: call.session_id.clone(),
        event_id: call.id.clone(),
        turn_id: call.turn_id.clone(),
        agent: call.agent.clone(),
        profile: d.profile.clone(),
        model: call.model.clone(),
        occurred_at: call.occurred_at.clone(),
        scenario: case.scenario.clone(),
        environment: case.environment.clone(),
        version,
        contribution: d.contribution.feedback.as_ref().map(|f| f.rating),
        point: SkillPoint {
            target_id,
            group,
            comparable,
            fingerprint: a.fingerprint.clone(),
            verdict: a.verdict,
            issues: a
                .checks
                .iter()
                .filter(|c| {
                    c.verdict != Pass
                        && c.verdict == a.verdict
                        && !(call.result == SkillResult::Observed
                            && c.kind == SkillCheckKind::Execution)
                })
                .map(|c| c.kind)
                .collect(),
            tokens: if d.turn_responses == d.measured_responses {
                d.turn_tokens.clone()
            } else {
                None
            },
            duration_ms: call.duration_ms,
            candidate: false,
        },
    })
}

pub(super) fn assess(
    hits: &mut Vec<Hit<'_>>,
    turns: &Turns<'_>,
    q: &SkillQuery<'_>,
    data: &SkillQualityData,
    snapshot: &mut SkillObservation,
) -> Option<SkillLab> {
    let filter = q.filter;
    let mut cohorts = BTreeMap::<Option<SkillVersion>, SkillCohort>::new();
    let mut samples = vec![];
    // A task review never supplies the per-invocation rating used by legacy rules.
    let mut defaults = SkillRules::default();
    if data.task_feedback.is_some() {
        defaults.acceptance = SkillAcceptance::Evidence;
    }
    let mut matched = 0;
    hits.retain_mut(|hit| {
        let mut call = invocation(hit, turns, q);
        let Some(d) = &call.details else {
            return false;
        };
        let target = &d.contribution.target_id;
        if filter.target_id.as_ref().is_some_and(|id| id != target) {
            return false;
        }
        let skill_id = skill_id(skill_name(hit.call));
        let rules = data.rules.get(&skill_id).unwrap_or(&defaults);
        let case = data.cases.get(target).cloned();
        let version = hit
            .call
            .skill
            .as_ref()
            .and_then(|s| s.version.clone())
            .or_else(|| {
                case.as_ref()?.version.as_ref().map(|v| SkillVersion {
                    label: v.clone(),
                    origin: SkillVersionOrigin::Manual,
                })
            });
        let chars = d.reply.as_ref().and_then(|_| {
            turns
                .get(hit.call.turn_id.as_str())?
                .reply
                .map(|(r, _)| r.chars)
        });
        let complete = snapshot
            .sources
            .iter()
            .any(|s| s.agent == call.agent && s.status == "ready" && s.readable);
        let checks = checks(&call, d, chars, rules, complete);
        let verdict = rule_verdict(call.result, &checks);
        if filter.verdict.is_some_and(|v| v != verdict) {
            return false;
        }
        if hit.at.is_none() {
            snapshot.undated += 1;
            if filter.window.is_some() || filter.days.unwrap_or(0) > 0 {
                return false;
            }
        }
        hit.verdict = Some(verdict);
        let on_page = filter.calls && matched >= q.offset && matched - q.offset < SKILL_PAGE;
        matched += 1;
        if filter.benchmark {
            let group = cohorts
                .entry(version.clone())
                .or_insert_with(|| SkillCohort {
                    version: version.clone(),
                    counts: Default::default(),
                    selected: 0,
                });
            record(&mut group.counts, verdict);
        }
        // Matrix and off-page records need only a verdict. A fingerprint is
        // needed to edit a visible call or validate a selected historical case.
        if !on_page && (!filter.benchmark || case.is_none()) {
            return true;
        }
        let fingerprint = digest((
            "contribution-only-v2",
            &skill_id,
            &version,
            &case,
            &rules,
            &call.result,
            &call.model,
            &call.product_id,
            &d.profile,
            &d.contribution,
            &d.reply,
            &call.file_events,
            (&d.turn_tokens, d.measured_responses, d.turn_responses),
            (call.duration_ms, chars, call.truncated, call.file_count),
            &checks,
        ));
        let a = SkillAssessment {
            skill_id,
            version,
            sample: case,
            verdict,
            checks,
            fingerprint,
        };
        if filter.benchmark
            && let Some(row) = sample(&call, d, &a)
        {
            if let Some(group) = cohorts.get_mut(&a.version) {
                group.selected += 1;
            }
            samples.push(row);
        }
        if on_page {
            call.assessment = Some(a);
            snapshot.calls.push(call);
        }
        true
    });
    if !filter.benchmark || hits.is_empty() {
        return None;
    }
    let skill_id = filter.skill_id.clone()?;
    let rules = data.rules.get(&skill_id).cloned().unwrap_or(defaults);
    samples.sort_by(|a, b| {
        a.scenario
            .cmp(&b.scenario)
            .then_with(|| b.occurred_at.cmp(&a.occurred_at))
            .then_with(|| a.target_id.cmp(&b.target_id))
    });
    let current: HashMap<_, _> = samples.iter().map(|s| (&s.target_id, s)).collect();
    let mut runs = vec![];
    for run in data.runs.iter().filter(|r| r.skill_id == skill_id) {
        // A partial view would reveal a revoked sample through its group totals.
        if !run
            .points
            .iter()
            .all(|p| current.contains_key(&p.target_id))
        {
            continue;
        }
        let mut historical = run.clone();
        historical.stale = rules != run.rules
            || run
                .points
                .iter()
                .any(|p| p.fingerprint != current[&p.target_id].point.fingerprint);
        runs.push(historical);
    }
    runs.sort_by(|a, b| b.created_at.cmp(&a.created_at));
    Some(SkillLab {
        skill_id,
        rules,
        cohorts: cohorts.into_values().collect(),
        samples,
        runs,
    })
}
