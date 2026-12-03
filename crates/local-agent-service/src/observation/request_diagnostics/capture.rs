use chrono::Utc;
use rusqlite::Connection;
use serde::Serialize;
use std::{
    collections::{HashMap, HashSet},
    sync::{
        Arc, Weak,
        atomic::{AtomicBool, Ordering},
    },
};

const LEASE_SECONDS: i64 = 30 * 60;

pub(super) struct Lease {
    until: Option<i64>,
    revoked: AtomicBool,
}

impl Lease {
    fn new(until: Option<i64>) -> Self {
        Self {
            until,
            revoked: AtomicBool::new(false),
        }
    }

    pub fn active(&self) -> bool {
        !self.revoked.load(Ordering::Acquire)
            && self
                .until
                .is_none_or(|until| until > Utc::now().timestamp())
    }

    fn revoke(&self) {
        self.revoked.store(true, Ordering::Release);
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Capture {
    available: bool,
    enabled: bool,
    default_enabled: bool,
    enabled_until: Option<String>,
}

pub(super) struct CaptureControl {
    default_enabled: bool,
    excluded: HashSet<String>,
    active: HashMap<String, Weak<Lease>>,
    temporary: HashMap<String, Arc<Lease>>,
}

impl CaptureControl {
    pub fn open(db: &Connection, default_enabled: bool) -> rusqlite::Result<Self> {
        let mut statement = db.prepare("SELECT connection FROM capture_exclusion")?;
        let excluded = statement
            .query_map([], |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(Self {
            default_enabled,
            excluded,
            active: HashMap::new(),
            temporary: HashMap::new(),
        })
    }

    pub fn lease(&mut self, connection: &str) -> Option<Arc<Lease>> {
        if !self.default_enabled {
            return self.temporary_lease(connection).cloned();
        }
        if self.excluded.contains(connection) {
            return None;
        }
        if let Some(lease) = self.active.get(connection).and_then(Weak::upgrade) {
            return Some(lease);
        }
        self.active.retain(|_, lease| lease.strong_count() > 0);
        let lease = Arc::new(Lease::new(None));
        self.active
            .insert(connection.to_owned(), Arc::downgrade(&lease));
        Some(lease)
    }

    pub fn set_default(&mut self, enabled: bool) {
        if enabled != self.default_enabled {
            self.default_enabled = enabled;
            for lease in self.active.drain().filter_map(|(_, lease)| lease.upgrade()) {
                lease.revoke();
            }
            for (_, lease) in self.temporary.drain() {
                lease.revoke();
            }
        }
    }

    pub fn set(
        &mut self,
        db: &Connection,
        connection: String,
        enabled: bool,
    ) -> Result<Capture, String> {
        if self.default_enabled {
            let sql = if enabled {
                "DELETE FROM capture_exclusion WHERE connection=?1"
            } else {
                "INSERT OR IGNORE INTO capture_exclusion (connection) VALUES (?1)"
            };
            db.execute(sql, [&connection])
                .map_err(|_| super::store::unavailable())?;
            if enabled {
                self.excluded.remove(&connection);
            } else {
                if let Some(lease) = self
                    .active
                    .remove(&connection)
                    .and_then(|lease| lease.upgrade())
                {
                    lease.revoke();
                }
                self.excluded.insert(connection.clone());
            }
        } else if enabled {
            self.temporary.retain(|_, lease| lease.active());
            if self.temporary.len() >= 128 && !self.temporary.contains_key(&connection) {
                return Err("正在临时采集的连接已达上限".into());
            }
            self.temporary.entry(connection.clone()).or_insert_with(|| {
                Arc::new(Lease::new(Some(Utc::now().timestamp() + LEASE_SECONDS)))
            });
        } else if let Some(lease) = self.temporary.remove(&connection) {
            lease.revoke();
        }
        Ok(self.status(Some(&connection)))
    }

    fn temporary_lease(&self, connection: &str) -> Option<&Arc<Lease>> {
        self.temporary
            .get(connection)
            .filter(|lease| lease.active())
    }

    pub fn status(&self, connection: Option<&str>) -> Capture {
        let until = connection
            .and_then(|connection| self.temporary_lease(connection))
            .and_then(|lease| lease.until);
        Capture {
            available: connection.is_some(),
            enabled: connection.is_some_and(|connection| {
                if self.default_enabled {
                    !self.excluded.contains(connection)
                } else {
                    until.is_some()
                }
            }),
            default_enabled: self.default_enabled,
            enabled_until: until.and_then(super::store::timestamp),
        }
    }
}
