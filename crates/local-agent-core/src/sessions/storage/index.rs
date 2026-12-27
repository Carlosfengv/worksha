use super::*;
use rusqlite::Transaction;
use std::collections::HashSet;

// Keep the original seconds column for retention and older readers. Only
// legacy timestamps with ties need an authorized rescan to recover their order.
pub(super) fn init_recency(db: &mut Connection) -> rusqlite::Result<()> {
    let tx = db.transaction()?;
    let has_millis: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('entries') WHERE name='millis')",
        [],
        |row| row.get(0),
    )?;
    if !has_millis {
        tx.execute_batch(
            "ALTER TABLE entries ADD COLUMN millis INTEGER NOT NULL DEFAULT 0;
             DROP INDEX IF EXISTS recent;
             UPDATE entries SET generation='' WHERE updated IN
               (SELECT updated FROM entries GROUP BY updated HAVING count(*)>1);",
        )?;
    }
    tx.execute_batch(
        "CREATE INDEX IF NOT EXISTS recent ON entries(updated,millis,key) WHERE payload IS NOT NULL;",
    )?;
    tx.commit()
}

pub(in crate::sessions) enum Lookup {
    Hit(Box<IndexedFile>),
    Evicted,
    Miss,
}
pub(in crate::sessions) fn key(path: &Path) -> String {
    format!("{:x}", Sha256::digest(path.as_os_str().as_encoded_bytes()))
}
fn version(
    agent: &str,
    stamp: FileStamp,
    subs: &jsonl::SubagentFiles,
    revision: Option<&str>,
) -> String {
    // Rebuild the Codex projection once from authorized files on upgrade.
    let schema = if agent == "codex" { 2 } else { 1 };
    format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(&(schema, stamp, subs, revision)).unwrap_or_default())
    )
}
fn generation(file: &IndexedFile) -> String {
    let mut generation = version(
        &file.agent,
        file.stamp,
        &file.subagents,
        file.database_revision.as_deref(),
    );
    // A merged snapshot must never be restored as a single transcript.
    if !file.segments.is_empty() {
        generation = format!(
            "{:x}",
            Sha256::new()
                .chain_update(b"codex-segments-v2")
                .chain_update(serde_json::to_vec(file.segments.as_ref()).unwrap_or_default())
                .finalize()
        );
        // Keep the first 64 bytes as the content digest; a single-file
        // lookup must never return a merged conversation.
        generation.push('+');
    }
    if let Some(title) = file.title_stamp {
        generation.push(':');
        generation.push_str(&format!(
            "{:x}",
            Sha256::digest(serde_json::to_vec(&title).unwrap_or_default())
        ));
    }
    generation
}
fn checksum(key: &str, version: &str, bytes: &[u8]) -> Vec<u8> {
    Sha256::new()
        .chain_update(key)
        .chain_update(version)
        .chain_update(bytes)
        .finalize()
        .to_vec()
}
pub(in crate::sessions) struct Hits(HashMap<String, String>);
impl Hits {
    pub(in crate::sessions) fn matches(&self, file: &IndexedFile) -> Option<bool> {
        self.0
            .get(&file.summary.id)
            .filter(|v| **v == generation(file))
            .map(|_| true)
    }
}
pub(in crate::sessions) fn search_text(s: &SessionSummary) -> String {
    format!(
        "{} {} {} {} {}",
        s.title,
        s.project_path.as_deref().unwrap_or(""),
        s.git_remote.as_deref().unwrap_or(""),
        s.native_id,
        s.git_branch.as_deref().unwrap_or("")
    )
    .to_lowercase()
}

impl Cache {
    /// Restore only the merged entries. The caller checks every constituent
    /// against the newly discovered paths before retaining any of them.
    pub(in crate::sessions) fn merged_files(
        &self,
        paths: &[PathBuf],
    ) -> HashMap<PathBuf, IndexedFile> {
        let mut files = HashMap::new();
        let Ok(state) = self.inner.lock() else {
            return files;
        };
        let Some(db) = state.db.as_ref() else {
            return files;
        };
        let Ok(mut stmt) = db.prepare(
            "SELECT key,generation,payload,checksum FROM entries
            WHERE agent='codex' AND substr(generation,65,1)='+' AND length(payload)<=67108864",
        ) else {
            return files;
        };
        let by_key: HashMap<_, _> = paths.iter().map(|p| (key(p), p)).collect();
        let Ok(rows) = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, Vec<u8>>(2)?,
                r.get::<_, Vec<u8>>(3)?,
            ))
        }) else {
            return files;
        };
        let mut taken = HashSet::new();
        for (key, version, bytes, hash) in rows.flatten() {
            let Some(&path) = by_key.get(&key) else {
                continue;
            };
            let Some(stamp) = stamp(path) else { continue };
            if checksum(&key, &version, &bytes) != hash {
                continue;
            }
            let Some(file) =
                snapshot::unpack(&bytes, "codex", path, stamp, Default::default(), None)
            else {
                continue;
            };
            if file.segments.len() < 2
                || generation(&file) != version
                || file
                    .segments
                    .last()
                    .is_none_or(|s| s.path != *path || s.stamp != stamp)
                || file.segments.iter().any(|s| !taken.insert(s.path.clone()))
            {
                continue;
            }
            files.insert(path.clone(), file);
        }
        files
    }

    pub(in crate::sessions) fn record_merged_restore(&self, count: usize) {
        if let Ok(mut state) = self.inner.lock() {
            state.restored += count as u64;
        }
    }

    pub(in crate::sessions) fn saved_keys(
        &self,
        agent: &str,
        ids: &HashSet<&str>,
    ) -> HashMap<String, String> {
        let read = || -> rusqlite::Result<HashMap<String, String>> {
            // No catalog lock is held here. Contention is not an empty index.
            let Ok(state) = self.inner.lock() else {
                return Ok(HashMap::new());
            };
            let Some(db) = state.db.as_ref() else {
                return Ok(HashMap::new());
            };
            let mut query = db.prepare("SELECT key,session FROM entries WHERE agent=?1 AND session IS NOT NULL AND payload IS NOT NULL")?;
            let mut rows = query.query([agent])?;
            let mut keys = HashMap::new();
            while let Some(row) = rows.next()? {
                let session: String = row.get(1)?;
                if ids.contains(session.as_str()) {
                    keys.insert(row.get(0)?, session);
                }
            }
            Ok(keys)
        };
        read().unwrap_or_default()
    }

    pub(in crate::sessions) fn search(&self, needle: &str) -> Option<Hits> {
        if needle.is_empty() {
            return None;
        }
        // A scanner may hold the DB while waiting for a consent check. Never
        // queue behind it while holding the catalog.
        let state = self.inner.try_lock().ok()?;
        if !state.config.settings.search {
            return None;
        }
        let db = state.db.as_ref()?;
        let indexed = needle.chars().count() >= 3 && !needle.contains('\0');
        let sql = if indexed {
            "SELECT e.session,e.generation FROM search s JOIN entries e ON e.id=s.rowid WHERE search MATCH ?1 AND instr(s.text,?2)>0"
        } else {
            "SELECT e.session,e.generation FROM search s JOIN entries e ON e.id=s.rowid WHERE instr(s.text,?2)>0"
        };
        let keyword = needle
            .chars()
            .take(3)
            .collect::<String>()
            .replace('"', "\"\"");
        let mut stmt = db.prepare_cached(sql).ok()?;
        let hits = stmt
            .query_map(params![format!("\"{keyword}\""), needle], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .ok()?
            .collect::<rusqlite::Result<_>>()
            .ok()?;
        Some(Hits(hits))
    }

    pub(in crate::sessions) fn lookup(
        &self,
        agent: &str,
        index_path: &Path,
        file: &Path,
        stamp: FileStamp,
        subs: &jsonl::SubagentFiles,
        revision: Option<&str>,
    ) -> Lookup {
        self.read_entry(agent, Some(index_path), file, stamp, subs, revision)
    }

    pub(in crate::sessions) fn saved_summary(
        &self,
        agent: &str,
        path: &Path,
        stamp: FileStamp,
        subs: &jsonl::SubagentFiles,
    ) -> Option<SessionSummary> {
        match self.read_entry(agent, None, path, stamp, subs, None) {
            Lookup::Hit(saved) => Some(saved.summary),
            _ => None,
        }
    }

    // Only a scanner with an index destination can count a restore or
    // mark damaged data for replacement. A startup preview is read-only.
    fn read_entry(
        &self,
        agent: &str,
        index_path: Option<&Path>,
        file: &Path,
        stamp: FileStamp,
        subs: &jsonl::SubagentFiles,
        revision: Option<&str>,
    ) -> Lookup {
        let Ok(state) = self.inner.lock() else {
            return Lookup::Miss;
        };
        let Some(db) = state.db.as_ref() else {
            return Lookup::Miss;
        };
        let key = key(index_path.unwrap_or(file));
        let content = version(agent, stamp, subs, revision);
        // The first digest covers transcript content. The second covers an
        // optional title index, so renaming only needs a metadata refresh.
        let Ok((generation, payload, hash)) = db.query_row(
            "SELECT generation,payload,checksum FROM entries
             WHERE agent=?1 AND key=?2 AND substr(generation,1,64)=?3
             AND (payload IS NULL OR length(payload)<=67108864)",
            params![agent, key, content],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, Option<Vec<u8>>>(1)?,
                    r.get::<_, Option<Vec<u8>>>(2)?,
                ))
            },
        ) else {
            return Lookup::Miss;
        };
        let Some(bytes) = payload else {
            return if warehouse::needs_backfill(db, &state.config.settings, agent) {
                Lookup::Miss
            } else {
                Lookup::Evicted
            };
        };
        // The compressed row is owned. A long inflate or JSON decode must not
        // block startup memory previews or another independent cache reader.
        let revision_at_read = state.config.revision;
        drop(state);
        let index = (hash.as_deref() == Some(checksum(&key, &generation, &bytes).as_slice()))
            .then(|| snapshot::unpack(&bytes, agent, file, stamp, subs.clone(), revision))
            .flatten();
        let Ok(mut state) = self.inner.lock() else {
            return Lookup::Miss;
        };
        if state.config.revision != revision_at_read || state.db.is_none() {
            return Lookup::Miss;
        }
        let Some(index) = index.filter(|f| f.segments.is_empty()) else {
            // Ensure publication replaces a damaged row even when the native
            // generation itself hasn't changed.
            if index_path.is_some()
                && let Some(db) = state.db.as_ref()
            {
                let _ = db.execute(
                    "UPDATE entries SET generation='' WHERE agent=?1 AND key=?2 AND generation=?3 AND payload=?4",
                    params![agent, key, generation, bytes],
                );
            }
            return Lookup::Miss;
        };
        if index_path.is_some() {
            state.restored += 1;
        }
        Lookup::Hit(Box::new(index))
    }

    pub(in crate::sessions) fn publish(
        &self,
        agent: &str,
        ctx: &SourceContext<'_>,
        source: &dyn ReadOnlySessionSource,
        scan: &SourceScan,
        previous: &HashMap<PathBuf, IndexedFile>,
    ) {
        if ctx.check().is_err() {
            return;
        }
        let Ok(mut state) = self.inner.lock() else {
            return;
        };
        let config = state.config.clone();
        let dirty = state.dirty;
        let backfill = state
            .db
            .as_ref()
            .is_some_and(|db| warehouse::needs_backfill(db, &config.settings, agent));
        let changed = backfill
            || scan.revision_delta > 0
            || dirty
            || state.failed.contains(agent)
            || (previous.is_empty() && !state.verified.contains(agent));
        let current = Utc::now().timestamp();
        if !changed && state.last_trim.is_some_and(|at| current - at < 3600) {
            return;
        }
        state.last_trim = Some(current);
        let Some(db) = state.db.as_mut() else { return };
        if !changed {
            if let Err(e) = trim(db, &config.settings) {
                state.error = Some(format!("无法回收会话缓存 {e}"));
            }
            return;
        }
        let mut save = || -> rusqlite::Result<bool> {
            let mut tx = db.transaction()?;
            tx.execute("DELETE FROM seen", [])?;
            let mut written = 0;
            let chunk = (u64::from(config.settings.max_mib) * MIB / 100).min(8 * MIB);
            let mut unique = HashSet::new();
            let mut files: Vec<_> = scan.files.iter().collect();
            let (mut occupied, mut count): (i64, u32) = tx.query_row(
                "SELECT coalesce(sum(size),0),count(*) FROM entries WHERE payload IS NOT NULL",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            files.sort_by_cached_key(|(path, file)| std::cmp::Reverse((modified(file), *path)));
            for (path, file) in files {
                if ctx.check().is_err() {
                    return Ok(false);
                }
                if written >= chunk {
                    // Bound WAL growth during initial import and body reindexing.
                    tx.commit()?;
                    db.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")?;
                    tx = db.transaction()?;
                    written = 0;
                }
                if !unique.insert(&file.summary.id) {
                    continue;
                }
                let key = key(path);
                tx.prepare_cached("INSERT OR IGNORE INTO seen VALUES(?1)")?
                    .execute([&key])?;
                if file.summary.partial {
                    continue;
                }
                // A previous scan may have cached a segment under its old
                // path. Retire only proven members of this logical session,
                // including when a different transcript is partially readable.
                for segment in file.segments.iter().filter(|s| s.path != *path) {
                    let old_key = self::key(&segment.path);
                    let old: Option<(i64,i64)> = tx.query_row(
                        "SELECT id,size FROM entries WHERE key=?1 AND agent=?2 AND session=?3 AND payload IS NOT NULL",
                        params![old_key, agent, file.summary.id], |r| Ok((r.get(0)?, r.get(1)?)),
                    ).optional()?;
                    if let Some((row, size)) = old {
                        remove(&tx, row, false)?;
                        occupied -= size;
                        count -= 1;
                        written += size as u64;
                    }
                }
                let generation = generation(file);
                let old = tx
                    .prepare_cached("SELECT id,generation,size FROM entries WHERE key=?1")?
                    .query_row([&key], |r| {
                        Ok((
                            r.get::<_, i64>(0)?,
                            r.get::<_, String>(1)?,
                            r.get::<_, i64>(2)?,
                        ))
                    })
                    .optional()?;
                let same = old.as_ref().is_some_and(|(_, v, _)| v == &generation);
                if same && !dirty && !backfill {
                    continue;
                }
                if same && old.as_ref().is_some_and(|(_, _, size)| *size > 0) {
                    warehouse::record(&tx, &config, file)?;
                    continue;
                }
                let mut prior_body = None;
                if let Some((id, prior, size)) = old {
                    if config.settings.bodies && size > 0 && prior.get(..64) == generation.get(..64)
                    {
                        prior_body = tx
                            .query_row("SELECT messages FROM bodies WHERE id=?1", [id], |r| {
                                r.get::<_, String>(0)
                            })
                            .optional()?;
                    }
                    occupied -= size;
                    count -= u32::from(size > 0);
                    written += size as u64;
                    remove(&tx, id, false)?;
                }
                let (updated, millis) = modified(file);
                let keep = updated >= cutoff(&config.settings);
                let limit = config.settings.max_sessions;
                let candidate = keep
                    && (count < limit
                        || (updated, millis)
                            >= tx.query_row(
                                "SELECT updated,millis FROM entries WHERE payload IS NOT NULL
                                 ORDER BY updated,millis,key LIMIT 1",
                                [],
                                |r| Ok((r.get(0)?, r.get(1)?)),
                            )?);
                let packed = candidate.then(|| snapshot::pack(file)).flatten();
                let mut text = if config.settings.search {
                    search_text(&file.summary)
                } else {
                    String::new()
                };
                let mut messages = String::new();
                if packed.is_some() && config.settings.bodies {
                    messages = prior_body.unwrap_or_else(|| conversation(ctx, source, file));
                    if !messages.is_empty() {
                        text.push('\n');
                        text.push_str(&messages.to_lowercase());
                    }
                }
                let size =
                    packed.as_ref().map_or(0, Vec::len) + text.len() * 4 + messages.len() + 512;
                let capacity = budget(&config.settings) as i64;
                let mut stored = packed.filter(|_| size as i64 <= capacity);
                while stored.is_some() && (occupied + size as i64 > capacity || count >= limit) {
                    let (id, n, oldest, ms, prior): (i64, i64, i64, u32, String) = tx.query_row(
                        "SELECT id,size,updated,millis,key FROM entries WHERE payload IS NOT NULL
                         ORDER BY updated,millis,key LIMIT 1",
                        [],
                        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
                    )?;
                    if (updated, millis, &key) <= (oldest, ms, &prior) {
                        stored = None;
                        break;
                    }
                    remove(&tx, id, true)?;
                    count -= 1;
                    occupied -= n;
                    written += n as u64;
                }
                if stored.is_some() {
                    count += 1;
                    occupied += size as i64;
                    written += size as u64;
                }
                written += 512;
                let hash = stored.as_ref().map(|b| checksum(&key, &generation, b));
                tx.execute(
                    "INSERT INTO entries(agent,key,generation,updated,millis,size,payload,checksum,session)
                     VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)",
                    params![
                        agent, key, generation, updated, millis,
                        if stored.is_some() { size as i64 } else { 0 },
                        stored, hash, stored.as_ref().map(|_| &file.summary.id)
                    ],
                )?;
                let id = tx.last_insert_rowid();
                if stored.is_some() {
                    if !text.is_empty() {
                        tx.execute(
                            "INSERT INTO search(rowid,text) VALUES(?1,?2)",
                            params![id, text],
                        )?;
                    }
                    if !messages.is_empty() {
                        tx.execute("INSERT INTO bodies VALUES(?1,?2)", params![id, messages])?;
                    }
                }
                if keep {
                    warehouse::record(&tx, &config, file)?;
                }
            }
            if scan.error.is_none() && scan.skipped == 0 {
                let ids = list(
                    &tx,
                    "SELECT id FROM entries WHERE agent=?1 AND payload IS NOT NULL AND key NOT IN seen",
                    [agent],
                )?;
                for id in ids {
                    remove(&tx, id, false)?;
                }
                if backfill {
                    tx.execute("INSERT OR IGNORE INTO warehouse_ready VALUES(?1)", [agent])?;
                }
            }
            if ctx.check().is_err() {
                return Ok(false);
            }
            tx.commit()?;
            trim(db, &config.settings)?;
            Ok(true)
        };
        match save() {
            Ok(false) => (),
            Ok(true) => {
                if !scan.files.is_empty() || scan.error.is_none() {
                    state.verified.insert(agent.to_owned());
                }
                state.failed.remove(agent);
                if state.failed.is_empty() {
                    state.error = None;
                }
                state.last_scan = Some(now());
            }
            Err(_) => {
                state.failed.insert(agent.to_owned());
                state.verified.remove(agent);
                state.error = Some("会话索引未能保存，请检查存储空间或重建索引".into());
            }
        }
    }
}

pub(super) fn modified(file: &IndexedFile) -> (i64, u32) {
    file.summary
        .updated_at
        .as_deref()
        .or(file.summary.created_at.as_deref())
        .and_then(|t| DateTime::parse_from_rfc3339(t).ok())
        .map(|t| (t.timestamp(), t.timestamp_subsec_millis()))
        .unwrap_or_else(|| {
            let ms = file.stamp.1 / 1_000_000;
            ((ms / 1000) as i64, (ms % 1000) as u32)
        })
}

fn conversation(
    ctx: &SourceContext<'_>,
    source: &dyn ReadOnlySessionSource,
    file: &IndexedFile,
) -> String {
    let mut text = String::new();
    let mut cursor = None;
    loop {
        if ctx.check().is_err() {
            return String::new();
        }
        let Ok(page) = source.conversation(ctx, file, cursor.as_deref(), None) else {
            return String::new();
        };
        for event in page.items {
            if matches!(event.kind.as_str(), "message" | "model")
                && matches!(event.role.as_deref(), Some("user" | "assistant"))
                && let Some(body) = event.text
            {
                if text.len() + body.len() > 16 * 1024 * 1024 {
                    return String::new();
                }
                text.push_str(&body);
                text.push('\n');
            }
        }
        if page.next_cursor.is_none() {
            break;
        }
        if cursor == page.next_cursor {
            return String::new();
        }
        cursor = page.next_cursor;
    }
    text
}

fn list(db: &Connection, sql: &str, args: impl rusqlite::Params) -> rusqlite::Result<Vec<i64>> {
    db.prepare(sql)?.query_map(args, |r| r.get(0))?.collect()
}
fn remove(tx: &Transaction<'_>, id: i64, marker: bool) -> rusqlite::Result<()> {
    tx.execute("DELETE FROM search WHERE rowid=?1", [id])?;
    tx.execute("DELETE FROM bodies WHERE id=?1", [id])?;
    tx.execute(
        if marker {
            "UPDATE entries SET size=0,payload=NULL,checksum=NULL,session=NULL WHERE id=?1"
        } else {
            "DELETE FROM entries WHERE id=?1"
        },
        [id],
    )?;
    Ok(())
}
fn budget(settings: &Settings) -> u64 {
    u64::from(settings.max_mib) * MIB / 2
}
fn cutoff(settings: &Settings) -> i64 {
    settings.retention_days.map_or(i64::MIN, |days| {
        Utc::now().timestamp() - i64::from(days) * 86400
    })
}

pub(super) fn trim(db: &mut Connection, settings: &Settings) -> rusqlite::Result<()> {
    let tx = db.transaction()?;
    let age = cutoff(settings);
    let obsolete = list(
        &tx,
        "SELECT id FROM (SELECT id,updated,row_number() OVER w AS n,sum(size) OVER w AS used FROM entries WHERE payload IS NOT NULL WINDOW w AS (ORDER BY updated DESC,millis DESC,key DESC)) WHERE updated<?1 OR n>?2 OR used>?3",
        params![age, settings.max_sessions, budget(settings) as i64],
    )?;
    for id in obsolete {
        remove(&tx, id, true)?;
    }
    tx.execute("DELETE FROM usage_facts WHERE updated<?1", [age])?;
    tx.execute("DELETE FROM queue WHERE updated<?1", [age])?;
    // FTS and warehouse pages count too, including rows without an active session.
    let target = i64::from(settings.max_mib) * 1024 * 1024 * 65 / 100;
    const OCCUPIED: &str = "SELECT (page_count-freelist_count)*page_size
        FROM pragma_page_count(),pragma_freelist_count(),pragma_page_size()";
    while tx.query_row(OCCUPIED, [], |r| r.get::<_, i64>(0))? > target {
        let ids = list(
            &tx,
            "SELECT id FROM entries WHERE payload IS NOT NULL
            ORDER BY updated,millis,key LIMIT 8",
            [],
        )?;
        if ids.is_empty() {
            let facts = tx.execute(
                "DELETE FROM usage_facts WHERE session_key IN
                (SELECT session_key FROM usage_facts ORDER BY updated LIMIT 128)",
                [],
            )?;
            let old = tx.execute(
                "DELETE FROM entries WHERE id IN
                (SELECT id FROM entries WHERE payload IS NULL ORDER BY updated,millis,key LIMIT 128)",
                [],
            )?;
            let sent = tx.execute(
                "DELETE FROM queue WHERE session_key IN
                (SELECT session_key FROM queue WHERE payload IS NULL ORDER BY updated LIMIT 128)",
                [],
            )?;
            if facts + old + sent == 0 {
                // Pending delivery records cannot be silently acknowledged to
                // make a newly requested smaller limit fit.
                return Err(rusqlite::Error::InvalidQuery);
            }
        }
        for id in ids {
            remove(&tx, id, true)?;
        }
    }
    tx.commit()?;
    db.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")?;
    Ok(())
}

pub(super) fn clear_index(db: &mut Connection) -> rusqlite::Result<()> {
    let tx = db.transaction()?;
    tx.execute_batch("DELETE FROM search; DELETE FROM bodies; DELETE FROM entries;")?;
    tx.commit()?;
    db.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")
}

pub(super) fn purge(db: &mut Connection, agent: Option<&str>) -> rusqlite::Result<()> {
    let tx = db.transaction()?;
    let ids = list(
        &tx,
        "SELECT id FROM entries WHERE ?1 IS NULL OR agent=?1",
        [agent],
    )?;
    for id in ids {
        remove(&tx, id, false)?;
    }
    for sql in [
        "DELETE FROM warehouse_ready WHERE ?1 IS NULL OR agent=?1",
        "DELETE FROM usage_facts WHERE ?1 IS NULL OR agent=?1",
        "DELETE FROM queue WHERE ?1 IS NULL OR agent=?1",
    ] {
        tx.execute(sql, [agent])?;
    }
    tx.commit()?;
    db.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")
}
