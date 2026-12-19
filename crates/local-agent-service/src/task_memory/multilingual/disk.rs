//! Local E5 acceleration for authorized, full-card projections only. Queries,
//! search-list views, and session-specific excerpts have no persistence target.
use super::{Key, Record};
use crate::task_memory::resident::Snapshot;
use local_agent_core::StoreWriter;
use rusqlite::{Connection, params};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    sync::{Arc, LazyLock},
};

const WIDTH: usize = 384;
const MAX_BYTES: usize = 1 + 4 * WIDTH * 4 + 32;
// Bump the encoding version if the prefixes, pooling or input layout change.
// The pinned manifest includes the tokenizer, model version and file hashes.
static VERSION: LazyLock<Key> = LazyLock::new(|| {
    let mut h = Sha256::new();
    h.update(b"worksha-e5-passage-v1/384/f32le");
    h.update(include_bytes!("../e5.json"));
    h.finalize().into()
});

#[derive(PartialEq)]
struct Target {
    id: String,
    revision: u32,
    updated: String,
    signature: Key,
}
impl Target {
    fn new(id: &str, revision: u32, updated: &str, key: &Key) -> Self {
        let mut h = Sha256::new();
        h.update(*VERSION);
        h.update(id.as_bytes());
        h.update(revision.to_le_bytes());
        h.update(updated.as_bytes());
        h.update(key);
        Self {
            id: id.into(),
            revision,
            updated: updated.into(),
            signature: h.finalize().into(),
        }
    }
    fn save(&self, db: &Connection, record: &Record) -> rusqlite::Result<usize> {
        let bytes = pack(&self.signature, record);
        // A slow encoder can finish after a forget, restore, edit or temporary
        // opt-out. Check the live row and its origins inside the write itself.
        db.execute(
            "INSERT OR REPLACE INTO task_memory_vectors(task_id,signature,payload)
            SELECT id,?4,?5 FROM task_memory_v1
            WHERE id=?1 AND revision=?2 AND updated_at=?3
            AND NOT EXISTS (SELECT 1 FROM json_each(document,'$.origins') AS o
                JOIN task_memory_temporary AS x ON x.identity=o.value)",
            params![
                self.id,
                self.revision,
                self.updated,
                &self.signature[..],
                bytes
            ],
        )
    }
}

pub(super) struct Cache {
    writer: StoreWriter,
    targets: HashMap<Key, Vec<Target>>,
}
impl Cache {
    pub fn new(writer: &StoreWriter, snapshot: &Snapshot) -> Self {
        let mut targets: HashMap<Key, Vec<Target>> = HashMap::new();
        for row in &snapshot.rows {
            let Some(material) = &row.material else {
                continue;
            };
            let t = &row.task;
            let key = material.features.key;
            targets.entry(key).or_default().push(Target::new(
                &t.id,
                t.revision,
                &t.updated_at,
                &key,
            ));
        }
        Self {
            writer: writer.clone(),
            targets,
        }
    }

    pub fn restore(
        &self,
        prior: Option<&Self>,
        ready: &HashMap<Key, Arc<Record>>,
    ) -> HashMap<Key, Arc<Record>> {
        let mut loaded = HashMap::new();
        let mut missing = Vec::new();
        for (key, targets) in &self.targets {
            if let Some(record) = ready.get(key) {
                // Identifier-only edits can leave the semantic key unchanged.
                if prior.and_then(|old| old.targets.get(key)) != Some(targets) {
                    self.publish(key, record);
                }
            } else {
                missing.push((*key, &targets[0]));
            }
        }
        for batch in missing.chunks(48) {
            let rows = {
                let Ok(db) = self.writer.connection() else {
                    continue;
                };
                let Ok(mut lookup) = db.prepare_cached(
                    "SELECT payload FROM task_memory_vectors
                    WHERE task_id=?1 AND signature=?2 AND length(payload)<=?3",
                ) else {
                    continue;
                };
                batch
                    .iter()
                    .filter_map(|(key, t)| {
                        let data = lookup
                            .query_row(params![t.id, &t.signature[..], MAX_BYTES as i64], |r| {
                                r.get::<_, Vec<u8>>(0)
                            })
                            .ok()?;
                        Some((*key, t.signature, data))
                    })
                    .collect::<Vec<_>>()
            };
            for (key, signature, bytes) in rows {
                if let Some(record) = unpack(&signature, &bytes) {
                    loaded.insert(key, Arc::new(record));
                }
            }
        }
        loaded
    }

    pub fn publish(&self, key: &Key, record: &Record) {
        if let Some(targets) = self.targets.get(key) {
            for target in targets {
                if let Ok(db) = self.writer.connection() {
                    // Cache writes are optional. Never fail a memory operation
                    // or delay the request thread on storage errors.
                    let _ = target.save(&db, record);
                }
            }
        }
    }
}

fn digest(signature: &Key, bytes: &[u8]) -> Key {
    let mut h = Sha256::new();
    h.update(signature);
    h.update(bytes);
    h.finalize().into()
}

fn pack(signature: &Key, record: &Record) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(MAX_BYTES);
    bytes.push(u8::from(record.focus[0].is_some()) | (u8::from(record.focus[1].is_some()) << 1));
    for view in [&record.title, &record.text]
        .into_iter()
        .chain(record.focus.iter().flatten())
    {
        for value in view {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
    }
    bytes.extend_from_slice(&digest(signature, &bytes));
    bytes
}

fn unpack(signature: &Key, bytes: &[u8]) -> Option<Record> {
    let (&flags, _) = bytes.split_first()?;
    let len = 1 + (2 + flags.count_ones() as usize) * WIDTH * 4;
    if flags > 3 || bytes.len() != len + 32 || digest(signature, &bytes[..len]) != bytes[len..] {
        return None;
    }
    let mut chunks = bytes[1..len].chunks_exact(WIDTH * 4);
    let mut view = || {
        let mut sum = 0f32;
        let mut values = Vec::with_capacity(WIDTH);
        for sample in chunks.next()?.chunks_exact(4) {
            let x = f32::from_le_bytes(sample.try_into().ok()?);
            sum += x * x;
            values.push(x);
        }
        ((sum - 1.).abs() < 0.001).then_some(values)
    };
    let title = view()?;
    let text = view()?;
    let mut focus = [None, None];
    for (i, dest) in focus.iter_mut().enumerate() {
        if flags & (1 << i) != 0 {
            *dest = Some(view()?);
        }
    }
    Some(Record { title, text, focus })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::task_memory::store::{REMOVE_TEMPORARY, VECTOR_SCHEMA};

    fn fixture() -> Record {
        let mut v = vec![0.; WIDTH];
        v[0] = 1.;
        Record {
            title: v.clone(),
            text: v.clone(),
            focus: [None, Some(v)],
        }
    }

    #[test]
    fn encoding_is_bounded_versioned_and_checked_before_reuse() {
        let target = Target::new("a", 1, "at", &[7; 32]);
        let mut data = fixture();
        let mut bytes = pack(&target.signature, &data);
        let record = unpack(&target.signature, &bytes).unwrap();
        assert_eq!(record.focus, data.focus);
        assert_eq!(record.text, data.text);
        for changed in [
            Target::new("a", 2, "at", &[7; 32]),
            Target::new("a", 1, "at", &[8; 32]),
            Target::new("b", 1, "at", &[7; 32]),
        ] {
            assert!(unpack(&changed.signature, &bytes).is_none());
        }
        assert!(unpack(&target.signature, &bytes[1..]).is_none());
        bytes[6] ^= 1;
        assert!(unpack(&target.signature, &bytes).is_none());
        for bad in [f32::NAN, f32::INFINITY, 0., 0.8] {
            data.title[0] = bad;
            assert!(unpack(&target.signature, &pack(&target.signature, &data)).is_none());
        }
    }

    #[test]
    fn sqlite_restart_and_late_encoder_cannot_restore_forgotten_sources() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("memory.sqlite3");
        let original = Target::new("a", 1, "start", &[3; 32]);
        let edited = Target::new("a", 2, "edit", &[9; 32]);
        let doc = fixture();
        {
            let db = Connection::open(&path).unwrap();
            db.execute_batch("CREATE TABLE task_memory_v1(id TEXT PRIMARY KEY,revision INTEGER, updated_at TEXT,document TEXT);
                CREATE TABLE task_memory_temporary(identity TEXT PRIMARY KEY);").unwrap();
            db.execute_batch(VECTOR_SCHEMA).unwrap();
            db.execute(
                "INSERT INTO task_memory_v1 VALUES ('a',1,'start',?)",
                [r#"{"origins":{"session":"source"}}"#],
            )
            .unwrap();
            assert_eq!(original.save(&db, &doc).unwrap(), 1);
        }
        let db = Connection::open(&path).unwrap();
        db.execute_batch(VECTOR_SCHEMA).unwrap();
        let bytes = db
            .query_row("SELECT payload FROM task_memory_vectors", [], |r| {
                r.get::<_, Vec<u8>>(0)
            })
            .unwrap();
        assert!(unpack(&original.signature, &bytes).is_some());
        let count = || {
            db.query_row("SELECT count(*) FROM task_memory_vectors", [], |r| {
                r.get::<_, i64>(0)
            })
            .unwrap()
        };
        db.execute_batch("UPDATE task_memory_v1 SET revision=2,updated_at='edit';")
            .unwrap();
        assert_eq!(count(), 0);
        assert_eq!(original.save(&db, &doc).unwrap(), 0);
        assert_eq!(edited.save(&db, &doc).unwrap(), 1);
        db.execute_batch("INSERT INTO task_memory_temporary VALUES ('source');")
            .unwrap();
        db.execute(REMOVE_TEMPORARY, ["source"]).unwrap();
        assert_eq!(count(), 0);
        assert_eq!(edited.save(&db, &doc).unwrap(), 0);
        db.execute_batch("DELETE FROM task_memory_temporary")
            .unwrap();
        assert_eq!(edited.save(&db, &doc).unwrap(), 1);
        db.execute_batch("DELETE FROM task_memory_v1").unwrap();
        assert_eq!(count(), 0);
        assert_eq!(edited.save(&db, &doc).unwrap(), 0);
    }
}
