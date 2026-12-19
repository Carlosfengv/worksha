use super::*;
use SkillCheckKind::*;
use serde_json::json;

fn fixture() -> SkillInvocation {
    serde_json::from_value(json!({
    "id":"call","agent":"claude","sessionId":"s","sessionTitle":"fixture","turnId":"t","result":"returned","fileCount":1,"truncated":false,
    "fileEvents":[{"writeId":"write","tool":"Write","operation":"write","path":"demo.md","shared":true,
      "evaluation":{"targetId":"w","feedback":{"rating":"modified","version":"a"}}}],
    "details":{"signal":"tool","participants":["a","b"],"participantCount":2,"measuredResponses":1,"turnResponses":2,"turnTokens":"50",
      "contribution":{"targetId":"c"},"reply":{"id":"reply","at":"now","references":[],"shared":true,
        "evaluation":{"targetId":"r","feedback":{"rating":"rejected","version":"b"}}}}
 })).unwrap()
}
fn check(call: &SkillInvocation, rules: &SkillRules, kind: SkillCheckKind) -> SkillVerdict {
    checks(call, call.details.as_ref().unwrap(), Some(5), rules, true)
        .into_iter()
        .find(|c| c.kind == kind)
        .unwrap()
        .verdict
}

#[test]
fn skill_observation_quality_distinguishes_output_feedback_and_partial_measurements() {
    let mut call = fixture();
    let mut rules = SkillRules {
        output: ExpectedOutput::File,
        file_suffix: Some(".md".into()),
        max_turn_tokens: Some(50),
        max_duration_ms: Some(1),
        ..Default::default()
    };
    assert_eq!(check(&call, &rules, Filename), Pass);
    assert_eq!(check(&call, &rules, Feedback), Unknown);
    assert_eq!(check(&call, &rules, TurnTokens), Unknown);
    assert_eq!(check(&call, &rules, Duration), Unknown);
    rules.max_turn_tokens = Some(49);
    rules.acceptance = SkillAcceptance::Direct;
    assert_eq!(check(&call, &rules, TurnTokens), Fail);
    assert_eq!(check(&call, &rules, Feedback), Unknown);
    rules.acceptance = SkillAcceptance::Adopted;
    rules.output = ExpectedOutput::Both;
    rules.min_reply_chars = Some(6);
    assert_eq!(check(&call, &rules, ReplyLength), Fail);
    assert_eq!(check(&call, &rules, Feedback), Unknown);
    call.details.as_mut().unwrap().contribution.feedback = Some(SkillFeedback {
        rating: SkillRating::Direct,
        reason: None,
        version: "c".into(),
    });
    assert_eq!(check(&call, &rules, Feedback), Pass);
    call.file_events[0].operation = "delete".into();
    assert_eq!(check(&call, &rules, Filename), Fail);
    assert_eq!(check(&call, &rules, Output), Fail);
    call.truncated = true;
    assert_eq!(check(&call, &rules, Filename), Unknown);
    assert_eq!(check(&call, &rules, Output), Unknown);
}

#[test]
fn skill_observation_rules_do_not_infer_contribution_or_execution() {
    let mut call = fixture();
    let mut rules = SkillRules::default();
    let verdict = |call: &SkillInvocation, rules: &SkillRules| {
        rule_verdict(
            call.result,
            &checks(call, call.details.as_ref().unwrap(), Some(5), rules, true),
        )
    };
    for shared in [true, false] {
        call.file_events[0].shared = shared;
        call.details
            .as_mut()
            .unwrap()
            .reply
            .as_mut()
            .unwrap()
            .shared = shared;
        assert_eq!(verdict(&call, &rules), Unknown);
    }
    for (rating, expected) in [
        (SkillRating::Modified, Pass),
        (SkillRating::Rejected, Fail),
        (SkillRating::Unsure, Unknown),
        (SkillRating::Direct, Pass),
    ] {
        call.details.as_mut().unwrap().contribution.feedback = Some(SkillFeedback {
            rating,
            reason: None,
            version: "v".into(),
        });
        assert_eq!(verdict(&call, &rules), expected);
        rules.acceptance = SkillAcceptance::Direct;
        assert_eq!(
            verdict(&call, &rules),
            if rating == SkillRating::Modified {
                Fail
            } else {
                expected
            }
        );
        rules.acceptance = SkillAcceptance::Adopted;
    }
    call.details.as_mut().unwrap().contribution.feedback = None;
    assert_eq!(verdict(&call, &rules), Unknown);
    rules.acceptance = SkillAcceptance::Evidence;
    for result in [SkillResult::Error, SkillResult::Unknown] {
        call.result = result;
        assert_eq!(verdict(&call, &rules), Unknown);
    }
    call.result = SkillResult::Observed;
    assert_eq!(check(&call, &rules, Execution), Unknown);
    assert_eq!(verdict(&call, &rules), Pass);
    call.details.as_mut().unwrap().reply = None;
    call.file_events.clear();
    assert_eq!(verdict(&call, &rules), Unknown);
}

#[test]
fn skill_observation_quality_pairs_only_same_conditions_and_complete_costs() {
    let mut call = fixture();
    let mut assessment = SkillAssessment {
        skill_id: "a".into(),
        fingerprint: "digest".into(),
        checks: vec![],
        verdict: Pass,
        sample: Some(SkillCase {
            scenario: "demo".into(),
            environment: "prod".into(),
            version: None,
        }),
        version: Some(SkillVersion {
            label: "1".into(),
            origin: SkillVersionOrigin::Recorded,
        }),
    };
    let point = |call: &SkillInvocation, assessment: &SkillAssessment| {
        sample(call, call.details.as_ref().unwrap(), assessment)
            .unwrap()
            .point
    };
    assert!(!point(&call, &assessment).comparable);
    call.model = Some("a".into());
    let base = point(&call, &assessment);
    assert!(base.comparable);
    assert!(base.tokens.is_none());
    assessment.version.as_mut().unwrap().label = "2".into();
    call.details.as_mut().unwrap().measured_responses = 2;
    let candidate = point(&call, &assessment);
    assert_eq!(candidate.group, base.group);
    assert_eq!(candidate.tokens.as_deref(), Some("50"));
    call.model = Some("b".into());
    assert_ne!(point(&call, &assessment).group, base.group);
    call.model = Some("a".into());
    assessment.sample.as_mut().unwrap().environment = "test".into();
    assert_ne!(point(&call, &assessment).group, base.group);
}
