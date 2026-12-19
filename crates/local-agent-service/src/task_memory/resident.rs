//! In-memory projections owned by a single live project grant. Nothing
//! here grants access or survives reauthorization or a service restart.
use super::{
    automatic::{Config, Grant, Rule},
    *,
};
use std::sync::{Arc, Mutex};

#[derive(Default)]
pub(super) struct Cache {
    ready: Mutex<Option<Arc<Snapshot>>>,
    building: Mutex<()>,
}

pub(super) struct Snapshot {
    change: u64,
    day: chrono::NaiveDate,
    // Remember relevant bindings, including unavailable ones. New unrelated
    // chat sessions do not invalidate an otherwise identical snapshot.
    bindings: HashMap<String, Option<String>>,
    pub aliases: aliases::Index,
    pub rows: Vec<Arc<Row>>,
}

pub(super) struct Row {
    pub task: Task,
    pub material: Option<Material>,
    pub aliases: Option<aliases::Hints>,
}

pub(super) struct Material {
    evidence: String,
    pub penalty: f32,
    pub features: hybrid::Features,
}

impl Material {
    pub fn new(task: &Task, session: &str, resume: bool) -> Option<Self> {
        let (evidence, penalty) = injection::evidence(task, session, resume)?;
        let features = hybrid::Features::new(&hybrid::Document {
            title: &task.title,
            concepts: &task.concepts,
            evidence: &evidence,
        });
        Some(Self {
            evidence,
            penalty,
            features,
        })
    }
    pub fn document<'a>(&'a self, t: &'a Task) -> hybrid::Document<'a> {
        hybrid::Document {
            title: &t.title,
            concepts: &t.concepts,
            evidence: &self.evidence,
        }
    }
}

fn binding<'a>(ctx: &'a Context<'_>, config: &Config, id: &str) -> Option<&'a str> {
    ctx.sources
        .get(id)
        .filter(|s| {
            !s.temporary && s.project_id == config.project_id && config.agents.contains(&s.agent)
        })
        .map(|s| s.identity.as_str())
}

impl Cache {
    fn cached(
        &self,
        ctx: &Context<'_>,
        rule: &Rule,
        day: chrono::NaiveDate,
    ) -> Result<Option<Arc<Snapshot>>> {
        let config = &rule.config;
        let prior = self.ready.lock().map_err(|_| unavailable())?.clone();
        Ok(prior.filter(|snapshot| {
            snapshot.change == rule.change
                && snapshot.day == day
                && snapshot
                    .bindings
                    .iter()
                    .all(|(id, value)| binding(ctx, config, id) == value.as_deref())
        }))
    }

    pub fn snapshot(&self, ctx: &Context<'_>, rule: &Rule) -> Result<Arc<Snapshot>> {
        let day = maintenance::today();
        if let Some(snapshot) = self.cached(ctx, rule, day)? {
            return Ok(snapshot);
        }
        // On a fresh grant the background warmer and a first request can
        // arrive together. Build once, and recheck the waiter's own view.
        let _builder = self.building.lock().map_err(|_| unavailable())?;
        if let Some(snapshot) = self.cached(ctx, rule, day)? {
            return Ok(snapshot);
        }
        let config = &rule.config;
        let prior = self.ready.lock().map_err(|_| unavailable())?.clone();
        let previous: HashMap<_, _> = prior
            .iter()
            .filter(|old| old.day == day)
            .flat_map(|old| &old.rows)
            .map(|row| (&row.task.id, row))
            .collect();
        let mut bindings = HashMap::new();
        let mut rows = Vec::new();
        let mut vocabulary = HashMap::new();
        let mut names = aliases::read(ctx.state, &config.project_id)?;
        for task in store::tasks(ctx.state)?
            .into_iter()
            .filter(|t| t.project_id == config.project_id)
        {
            for id in task.origins.keys() {
                bindings
                    .entry(id.clone())
                    .or_insert_with(|| binding(ctx, config, id).map(str::to_owned));
            }
            if task.origins.is_empty()
                || !task
                    .origins
                    .iter()
                    .all(|(id, identity)| bindings[id].as_ref() == Some(identity))
            {
                continue;
            }
            let translated = names.remove(&task.id);
            if let Some(&row) = previous.get(&task.id)
                && row.task == task
                && row.aliases.as_ref().map(|h| &h.names) == translated.as_ref()
            {
                rows.push(row.clone());
                continue;
            }
            let material = if !task.auto_use.paused
                && (task.eligible(config.confirmed_only, config.auto_decisions)
                    || rule.may_resume(&task))
            {
                Material::new(&task, "", task.progress_only())
            } else {
                None
            };
            let aliases = translated
                .filter(|_| {
                    material
                        .as_ref()
                        .is_some_and(|m| m.evidence.contains(&task.title))
                })
                .map(|names| aliases::Hints::prepare(names, &mut vocabulary));
            rows.push(Arc::new(Row {
                task,
                material,
                aliases,
            }));
        }
        // Do not hold the database or ready slot while tokenizing. A concurrent
        // commit may invalidate this read before it can be published.
        if automatic::load(ctx.state, &config.project_id)?
            .is_none_or(|r| r.id != rule.id || r.change != rule.change)
            || maintenance::today() != day
        {
            return Err(changed());
        }
        let result = Arc::new(Snapshot {
            day,
            change: rule.change,
            bindings,
            aliases: aliases::Index::build(rows.iter().map(|row| {
                row.aliases
                    .as_ref()
                    .filter(|_| row.material.as_ref().is_some_and(|m| m.penalty == 0.))
            })),
            rows,
        });
        let mut slot = self.ready.lock().map_err(|_| unavailable())?;
        if slot.as_ref().is_none_or(|s| s.change <= rule.change) {
            *slot = Some(result.clone());
        }
        Ok(result)
    }
}

pub(super) fn warm(state: &AppState, project: &str, grant: &Grant) -> Result<()> {
    let ctx = Context::open(state, Some(&grant.scope))?;
    let rule = automatic::current(&ctx, project, grant)?;
    let snapshot = grant.resident.snapshot(&ctx, &rule)?;
    let (docs, features): (Vec<_>, Vec<_>) = snapshot
        .rows
        .iter()
        .filter_map(|row| {
            let material = row.material.as_ref()?;
            Some((material.document(&row.task), &material.features))
        })
        .unzip();
    grant.vectors.multilingual.sync(
        &state.store,
        &snapshot,
        &docs,
        &features,
        &state.readonly.memory_models,
    );
    if docs.len() <= 128 {
        for doc in docs.iter().take(12) {
            grant.vectors.warm(doc);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mixed_sources_use_the_same_filtered_excerpt_for_tokens_vectors_and_wire() {
        let task: Task = serde_json::from_value(json!({
            "id":"a","revision":1,"updatedAt":"now","title":"调度","projectId":"p",
            "partial":false,"origins":{"c":"one","o":"two"},
            "entries":[
                {"key":"k1","sessionId":"c","eventId":"first","kind":"decision","text":"cobalt 31","author":"用户"},
                {"key":"k2","sessionId":"o","eventId":"second","kind":"decision","text":"river 42","author":"用户"}
            ]
        })).unwrap();
        let all = Material::new(&task, "", false).unwrap();
        let other = Material::new(&task, "c", false).unwrap();
        let (note, evidence) = injection::snippet(&task, "c").unwrap();
        assert_eq!(evidence, other.evidence);
        assert!(!note.contains("cobalt") && note.contains("river"));
        let query = retrieval::terms("cobalt");
        assert_eq!(other.features.words.literal(&query), 0);
        assert!(all.features.words.literal(&query) > 0);
        assert_ne!(all.features.key, other.features.key);
    }
}
