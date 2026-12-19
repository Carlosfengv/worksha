//! Quality data shares the plugin's private store and quota with usage feedback.
//! The client only chooses inputs. Results and versions are derived by the host.
use super::{Checked, PlatformStore, Result, fail};
use local_agent_core::plugin::platform::*;
use rusqlite::{Connection, params};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

pub(super) fn load(
    db: &Connection,
    plugin: &str,
    feedback: &mut BTreeMap<String, SkillFeedback>,
    task_outcomes: bool,
) -> Result<SkillQualityData> {
    let mut stmt = db
        .prepare("SELECT key,value_json FROM ext_data_kv WHERE plugin_id=?1 ORDER BY key")
        .checked("unavailable")?;
    let mut rows = stmt.query([plugin]).checked("unavailable")?;
    let mut data = SkillQualityData {
        task_feedback: task_outcomes.then(BTreeMap::new),
        ..Default::default()
    };
    let mut hash = Sha256::new();
    while let Some(row) = rows.next().checked("unavailable")? {
        let key: String = row.get(0).checked("invalid_record")?;
        let json: String = row.get(1).checked("invalid_record")?;
        // Satisfaction changes neither the evidence nor a report's revision.
        if key.starts_with("t_") && key.len() == 64 {
            if let Some(tasks) = &mut data.task_feedback {
                tasks.insert(key, serde_json::from_str(&json).checked("invalid_record")?);
            }
            continue;
        }
        hash.update(key.as_bytes());
        hash.update([0]);
        hash.update(json.as_bytes());
        hash.update([0]);
        match key.split_once('_') {
            Some(("s", _)) if key.len() == 64 => {
                if let Ok(value) = serde_json::from_str(&json) {
                    feedback.insert(key, value);
                }
            }
            Some(("q", id)) => {
                data.rules.insert(
                    id.into(),
                    serde_json::from_str(&json).checked("invalid_record")?,
                );
            }
            Some(("b", id)) => {
                data.cases.insert(
                    format!("s_{id}"),
                    serde_json::from_str(&json).checked("invalid_record")?,
                );
            }
            Some(("r", _)) => data
                .runs
                .push(serde_json::from_str(&json).checked("invalid_record")?),
            _ => {}
        }
    }
    data.revision = format!("{:x}", hash.finalize());
    Ok(data)
}

fn label(value: &str) -> bool {
    !value.is_empty()
        && value.trim() == value
        && value.chars().count() <= 80
        && !value.chars().any(char::is_control)
}
fn valid_rules(r: &SkillRules, writes: bool) -> bool {
    let file = matches!(r.output, ExpectedOutput::File | ExpectedOutput::Both);
    let reply = matches!(r.output, ExpectedOutput::Reply | ExpectedOutput::Both);
    (!file || writes)
        && r.file_suffix
            .as_deref()
            .is_none_or(|s| file && label(s) && !s.contains(['/', '\\', '*', '?']))
        && r.min_reply_chars.is_none_or(|v| reply && v > 0)
        && r.max_turn_tokens != Some(0)
        && r.max_duration_ms != Some(0)
}

fn has_pair(points: &[SkillPoint]) -> bool {
    let mut groups = BTreeMap::new();
    for point in points {
        if point.comparable
            && point.verdict != SkillVerdict::Unknown
            && *groups.entry(&point.group).or_insert(point.candidate) != point.candidate
        {
            return true;
        }
    }
    false
}

fn benchmark(
    lab: &SkillLab,
    baseline: SkillVersion,
    candidate: Option<SkillVersion>,
    targets: BTreeMap<String, String>,
) -> Result<SkillBenchmark> {
    if targets.is_empty()
        || targets.len() > MAX_BENCH_SAMPLES
        || candidate.as_ref() == Some(&baseline)
    {
        return Err(fail("invalid_input"));
    }
    if lab.runs.len() >= MAX_BENCH_RUNS {
        return Err(fail("resource_limit"));
    }
    let mut points = vec![];
    let mut turns = BTreeSet::new();
    for (id, fingerprint) in targets {
        let sample = lab
            .samples
            .iter()
            .find(|s| s.target_id == id && s.point.fingerprint == fingerprint)
            .ok_or(fail("stale_snapshot"))?;
        let mut point = sample.point.clone();
        point.candidate = candidate.as_ref() == Some(&sample.version);
        if (!point.candidate && sample.version != baseline)
            || !turns.insert(sample.turn_id.as_ref().ok_or(fail("invalid_input"))?)
        {
            return Err(fail("invalid_input"));
        }
        points.push(point);
    }
    if candidate.is_some() && !has_pair(&points) {
        return Err(fail("invalid_input"));
    }
    Ok(SkillBenchmark {
        id: uuid::Uuid::new_v4().to_string(),
        skill_id: lab.skill_id.clone(),
        created_at: chrono::Utc::now().to_rfc3339(),
        baseline,
        candidate,
        rules: lab.rules.clone(),
        points,
        stale: false,
    })
}

pub(super) fn write(
    db: &Connection,
    plugin: &str,
    snapshot: &SkillObservation,
    def: &SkillObservationDef,
    change: SkillQualityChange,
) -> Result<()> {
    if snapshot.quality_revision.as_ref() != Some(&change.revision)
        || load(db, plugin, &mut BTreeMap::new(), false)?.revision != change.revision
    {
        return Err(fail("stale_snapshot"));
    }
    let lab = || snapshot.lab.as_ref().ok_or(fail("stale_snapshot"));
    let (key, value) = match change.action {
        SkillQualityAction::SetCase {
            target_id,
            fingerprint,
            sample,
        } => {
            let a = snapshot
                .calls
                .iter()
                .find(|c| {
                    c.turn_id.is_some()
                        && c.details
                            .as_ref()
                            .is_some_and(|d| d.contribution.target_id == target_id)
                })
                .and_then(|c| c.assessment.as_ref())
                .filter(|a| a.skill_id != "unknown" && a.fingerprint == fingerprint)
                .ok_or(fail("stale_snapshot"))?;
            if let Some(case) = &sample {
                let manual = a
                    .version
                    .as_ref()
                    .is_none_or(|v| v.origin == SkillVersionOrigin::Manual);
                if !label(&case.scenario)
                    || !label(&case.environment)
                    || manual != case.version.is_some()
                    || case.version.as_deref().is_some_and(|v| !label(v))
                {
                    return Err(fail("invalid_input"));
                }
            }
            (
                format!("b_{}", &target_id[2..]),
                sample
                    .map(|s| serde_json::to_string(&s))
                    .transpose()
                    .checked("invalid_record")?,
            )
        }
        SkillQualityAction::SetRules { rules } => {
            if !valid_rules(&rules, def.include_writes) {
                return Err(fail("invalid_input"));
            }
            (
                format!("q_{}", lab()?.skill_id),
                Some(serde_json::to_string(&rules).checked("invalid_record")?),
            )
        }
        SkillQualityAction::Run {
            baseline,
            candidate,
            targets,
        } => {
            let run = benchmark(lab()?, baseline, candidate, targets)?;
            (
                format!("r_{}", run.id),
                Some(serde_json::to_string(&run).checked("invalid_record")?),
            )
        }
        SkillQualityAction::DeleteRun { id } => {
            if !lab()?.runs.iter().any(|r| r.id == id) {
                return Err(fail("stale_snapshot"));
            }
            (format!("r_{id}"), None)
        }
    };
    if let Some(json) = value {
        PlatformStore::put_value(db, plugin, &key, &json)?;
    } else {
        db.execute(
            "DELETE FROM ext_data_kv WHERE plugin_id=?1 AND key=?2",
            params![plugin, key],
        )
        .checked("unavailable")?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skill_observation_pairs_require_two_decided_sides_in_one_group() {
        let point = |group: &str, candidate, verdict, comparable| SkillPoint {
            group: group.into(),
            candidate,
            verdict,
            comparable,
            target_id: String::new(),
            fingerprint: String::new(),
            issues: vec![],
            tokens: None,
            duration_ms: None,
        };
        use SkillVerdict::*;
        let mut points = vec![
            point("a", false, Pass, true),
            point("a", false, Fail, true),
            point("a", true, Unknown, true),
            point("a", true, Pass, false),
            point("b", true, Fail, true),
        ];
        assert!(!has_pair(&points));
        points.push(point("b", false, Pass, true));
        assert!(has_pair(&points));
    }
}
