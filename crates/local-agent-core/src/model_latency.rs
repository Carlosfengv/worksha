use crate::{Store, providers::ConfigError};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use serde::{Deserialize, Serialize};

pub const DEFAULT_FRESHNESS_SECONDS: u32 = 1800;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub enum Scope {
    Provider { id: String, model: String },
    Service { id: String },
}

impl Scope {
    fn key(&self) -> String {
        serde_json::to_string(self).expect("serializable latency scope")
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Preference {
    pub freshness_seconds: u32,
    pub slow_threshold_ms: Option<u32>,
}

impl Default for Preference {
    fn default() -> Self {
        Self {
            freshness_seconds: DEFAULT_FRESHNESS_SECONDS,
            slow_threshold_ms: None,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Configure {
    pub target_revision: u64,
    pub expected_revision: u64,
    pub interval_minutes: Option<u16>,
    pub preference: Option<Preference>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum Action {
    Usage,
    View { scope: Scope },
    Configure { scope: Scope, settings: Configure },
    Measure { scope: Scope, target_revision: u64 },
}

impl Action {
    pub fn scope(&self) -> Option<&Scope> {
        match self {
            Self::View { scope } | Self::Configure { scope, .. } | Self::Measure { scope, .. } => {
                Some(scope)
            }
            Self::Usage => None,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Profile {
    pub scope: Scope,
    pub revision: u64,
    pub target_revision: u64,
    pub interval_minutes: Option<u16>,
    pub preference: Option<Preference>,
    pub queued: bool,
    pub next_due_ms: Option<i64>,
}

fn unavailable(_: impl std::fmt::Display) -> ConfigError {
    ConfigError::new("unavailable", "测速设置暂不可读取或保存")
}

pub(crate) fn initialize(db: &Connection) -> rusqlite::Result<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS model_latency_profiles (
            scope TEXT PRIMARY KEY, value TEXT NOT NULL CHECK(json_valid(value)), next_due_ms INTEGER
         ) WITHOUT ROWID;
         CREATE INDEX IF NOT EXISTS model_latency_due ON model_latency_profiles(next_due_ms)
            WHERE next_due_ms IS NOT NULL;",
    )
}

fn load(db: &Connection, scope: &Scope) -> Result<Option<Profile>, ConfigError> {
    db.query_row(
        "SELECT value FROM model_latency_profiles WHERE scope=?1",
        [scope.key()],
        |row| row.get::<_, String>(0),
    )
    .optional()
    .map_err(unavailable)?
    .map(|raw| serde_json::from_str(&raw).map_err(unavailable))
    .transpose()
}

fn save(db: &Connection, profile: &Profile) -> Result<(), ConfigError> {
    let value = serde_json::to_string(profile).map_err(unavailable)?;
    db.execute(
        "INSERT INTO model_latency_profiles VALUES(?1,?2,?3)
         ON CONFLICT(scope) DO UPDATE SET value=excluded.value,next_due_ms=excluded.next_due_ms",
        params![profile.scope.key(), value, profile.next_due_ms],
    )
    .map_err(unavailable)?;
    Ok(())
}

impl Store {
    pub fn latency_profile(&self, scope: &Scope) -> Result<Option<Profile>, ConfigError> {
        load(&self.connection, scope)
    }

    pub fn configure_latency(
        &self,
        scope: Scope,
        input: Configure,
        now: i64,
    ) -> Result<Profile, ConfigError> {
        if input
            .interval_minutes
            .is_some_and(|n| ![5, 15, 30].contains(&n))
            || input.preference.is_some_and(|options| {
                !matches!(scope, Scope::Service { .. })
                    || !(60..=3600).contains(&options.freshness_seconds)
                    || options
                        .slow_threshold_ms
                        .is_some_and(|n| !(100..=60_000).contains(&n))
            })
        {
            return Err(ConfigError::new(
                "invalid_latency",
                "测速周期或延迟排序参数不在有效范围内",
            ));
        }
        let tx = Transaction::new_unchecked(&self.connection, TransactionBehavior::Immediate)
            .map_err(unavailable)?;
        let revision = load(&tx, &scope)?.map_or(0, |old| old.revision);
        if revision != input.expected_revision {
            return Err(ConfigError::new("conflict", "测速设置已变化，请重新读取"));
        }
        let profile = Profile {
            scope,
            revision: revision.saturating_add(1),
            target_revision: input.target_revision,
            interval_minutes: input.interval_minutes,
            preference: input.preference,
            queued: false,
            next_due_ms: input
                .interval_minutes
                .map(|n| now.saturating_add(i64::from(n) * 60_000)),
        };
        save(&tx, &profile)?;
        tx.commit().map_err(unavailable)?;
        Ok(profile)
    }

    pub fn queue_latency_probe(
        &self,
        scope: Scope,
        target_revision: u64,
        now: i64,
    ) -> Result<Profile, ConfigError> {
        let tx = Transaction::new_unchecked(&self.connection, TransactionBehavior::Immediate)
            .map_err(unavailable)?;
        let old = load(&tx, &scope)?;
        let revision = old.as_ref().map_or(0, |profile| profile.revision);
        let mut profile = old
            .filter(|p| p.target_revision == target_revision)
            .unwrap_or(Profile {
                scope,
                revision: revision.saturating_add(1),
                target_revision,
                interval_minutes: None,
                preference: None,
                queued: false,
                next_due_ms: None,
            });
        profile.queued = true;
        profile.next_due_ms = Some(now);
        save(&tx, &profile)?;
        tx.commit().map_err(unavailable)?;
        Ok(profile)
    }

    pub fn claim_latency_probe(&self, now: i64) -> Result<Option<Profile>, ConfigError> {
        let tx = Transaction::new_unchecked(&self.connection, TransactionBehavior::Immediate)
            .map_err(unavailable)?;
        let raw: Option<String> = tx.query_row(
            "SELECT value FROM model_latency_profiles WHERE next_due_ms<=?1 ORDER BY next_due_ms,scope LIMIT 1",
            [now],
            |row| row.get(0),
        ).optional().map_err(unavailable)?;
        let Some(raw) = raw else { return Ok(None) };
        let mut profile: Profile = serde_json::from_str(&raw).map_err(unavailable)?;
        profile.queued = false;
        profile.next_due_ms = profile
            .interval_minutes
            .map(|n| now.saturating_add(i64::from(n) * 60_000));
        save(&tx, &profile)?;
        tx.commit().map_err(unavailable)?;
        Ok(Some(profile))
    }
}

/// With no threshold, unmeasured slots keep their configured positions. An
/// explicit slow threshold allows a measured slow target to follow an unknown one.
pub fn latency_order(scores: &[Option<f64>], threshold: Option<u32>) -> Vec<usize> {
    let mut order: Vec<_> = (0..scores.len()).collect();
    if let Some(threshold) = threshold {
        let threshold = f64::from(threshold);
        let key = |index: usize| match scores[index].filter(|ms| ms.is_finite() && *ms > 0.0) {
            Some(ms) if ms < threshold => (0, ms),
            Some(ms) => (2, ms),
            None => (1, 0.0),
        };
        order.sort_by(|&a, &b| {
            let (a_category, a_ms) = key(a);
            let (b_category, b_ms) = key(b);
            a_category
                .cmp(&b_category)
                .then_with(|| a_ms.total_cmp(&b_ms))
        });
    } else {
        let valid = |index: usize| scores[index].filter(|ms| ms.is_finite() && *ms > 0.0);
        let mut slots: Vec<_> = order
            .iter()
            .copied()
            .filter(|&index| valid(index).is_some())
            .collect();
        let mut ranked = slots.clone();
        ranked.sort_by(|&a, &b| valid(a).unwrap().total_cmp(&valid(b).unwrap()));
        for (index, replacement) in slots.drain(..).zip(ranked) {
            order[index] = replacement;
        }
    }
    order
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn latency_keeps_unknown_slots_and_orders_measured_targets_stably() {
        let scores = [Some(3500.0), None, Some(25.0), Some(25.0)];
        assert_eq!(latency_order(&scores, None), vec![2, 1, 3, 0]);
        assert_eq!(latency_order(&scores, Some(3000)), vec![2, 3, 1, 0]);
        assert_eq!(latency_order(&[None, None], Some(3000)), vec![0, 1]);
    }

    #[test]
    fn schedules_are_opt_in_revision_bound_and_survive_restart() {
        let dir = tempfile::tempdir().unwrap();
        let legacy = Store::open(dir.path()).unwrap();
        legacy
            .connection
            .execute_batch("DROP TABLE model_latency_profiles")
            .unwrap();
        drop(legacy);
        let scope = Scope::Service {
            id: "fixture-service".into(),
        };
        {
            let store = Store::open(dir.path()).unwrap();
            assert!(store.claim_latency_probe(100).unwrap().is_none());
            let settings = Configure {
                target_revision: 1,
                expected_revision: 0,
                interval_minutes: Some(5),
                preference: Some(Preference::default()),
            };
            let saved = store
                .configure_latency(scope.clone(), settings.clone(), 100)
                .unwrap();
            assert_eq!(saved.next_due_ms, Some(300_100));
            assert_eq!(
                store
                    .configure_latency(scope.clone(), settings, 101)
                    .unwrap_err()
                    .code,
                "conflict"
            );
            assert!(store.claim_latency_probe(300_099).unwrap().is_none());
        }
        let store = Store::open(dir.path()).unwrap();
        let job = store.claim_latency_probe(300_100).unwrap().unwrap();
        assert_eq!(job.target_revision, 1);
        assert_eq!(job.next_due_ms, Some(600_100));
        assert!(store.claim_latency_probe(300_100).unwrap().is_none());
        let new_target = store.queue_latency_probe(scope, 2, 310_000).unwrap();
        assert!(new_target.queued);
        assert!(new_target.interval_minutes.is_none());
        assert!(new_target.preference.is_none());
        assert!(store.claim_latency_probe(310_000).unwrap().is_some());
        assert!(store.claim_latency_probe(310_000).unwrap().is_none());
    }
}
