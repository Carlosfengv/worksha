use super::super::{Checked, Manager, Result, fail, package as legacy, run_sync};
use super::{
    package::can_persist_watch,
    runtime::{self, Context},
    store::{Grant, Installed, Lease, SavedWatch, decode},
};
use local_agent_core::plugin::full as f;
use rusqlite::{Connection, OptionalExtension, params};
use std::sync::Arc;

// The shared writer has a shorter acquisition timeout than some startup jobs.
// Retry only the unfinished step, never replay an already activated source.
async fn retry_restore<T, F: Future<Output = Result<T>>>(
    mut attempt: impl FnMut() -> F,
) -> Result<T> {
    let mut delays = [150, 350, 750, 1500, 3000].into_iter();
    loop {
        match attempt().await {
            Err(e) if matches!(e.code, "busy" | "unavailable") => {
                let Some(ms) = delays.next() else {
                    return Err(e);
                };
                tokio::time::sleep(std::time::Duration::from_millis(ms)).await;
            }
            result => return result,
        }
    }
}

/// Publisher trust has a distinct identity for each approval, including
/// approval of the same key after revocation.
pub(super) fn publisher_ticket(
    db: &Connection,
    package: &Installed,
    create: bool,
) -> Result<Option<String>> {
    let publisher = &package.manifest.publisher;
    if create {
        db.execute(
            "INSERT OR IGNORE INTO ext_host_publisher_source_tickets
             SELECT id,?3 FROM ext_host_publishers WHERE id=?1 AND public_key=?2",
            params![
                publisher,
                package.signing_key,
                uuid::Uuid::new_v4().to_string()
            ],
        )
        .checked("unavailable")?;
    }
    db.query_row(
        "SELECT ticket FROM ext_host_publisher_source_tickets
         JOIN ext_host_publishers ON publisher=id WHERE id=?1 AND public_key=?2",
        params![publisher, package.signing_key],
        |row| row.get(0),
    )
    .optional()
    .checked("unavailable")
}

impl Manager {
    pub(super) fn invalidate_changed_watch(&self, grant: &Grant) -> Result<()> {
        if !grant.persist_watch {
            return Ok(());
        }
        let mut host = self.full.lock().checked("unavailable")?;
        let id = &grant.lease.id;
        if host.grants.get(id) != Some(grant) {
            return Ok(());
        }
        let db = host.db()?;
        let tx = db.unchecked_transaction().checked("unavailable")?;
        tx.execute(
            "DELETE FROM ext_source_full_saved_sources WHERE plugin_id=?1",
            [id],
        )
        .checked("unavailable")?;
        tx.execute(
            "DELETE FROM ext_source_full_projections WHERE plugin_id=?1",
            [id],
        )
        .checked("unavailable")?;
        tx.commit().checked("unavailable")?;
        drop(db);
        host.grants.remove(id);
        host.projections.remove(id);
        host.failures
            .insert(id.clone(), (grant.lease.clone(), "grant_revoked"));
        drop(host);
        self.notify_lease_change();
        Ok(())
    }

    pub(crate) async fn restore_saved_sources(
        self: &Arc<Self>,
        intake: Arc<crate::plugin_host::intake::Intake>,
        home: &std::path::Path,
    ) -> Result<()> {
        let ids = retry_restore(|| async {
            self.ensure_running()?;
            let manager = self.clone();
            run_sync(move || manager.saved_source_ids()).await
        })
        .await?;
        for id in ids {
            let restored = retry_restore(|| async {
                self.ensure_running()?;
                let _gate = self.gate(&id)?.lock_owned().await;
                let manager = self.clone();
                let home = home.to_owned();
                let id = id.clone();
                run_sync(move || manager.restore_saved_watch(&id, &home)).await
            })
            .await;
            match restored {
                Ok(Some(query)) => match self.watch_source(query.clone(), intake.clone()) {
                    Ok(()) => {
                        let _ = self.full_refresh(query).await;
                    }
                    Err(error) => eprintln!("会话来源的监听未启动（{}）。", error.code),
                },
                Ok(None) => (),
                Err(error) => eprintln!("会话来源未恢复（{}）。", error.code),
            }
        }
        Ok(())
    }

    fn saved_source_ids(&self) -> Result<Vec<String>> {
        // Earlier persisted display consent implied a watch only for one
        // source. New authority always has an explicit true marker.
        let db = self.db.lock()?;
        db.execute(
            "DELETE FROM ext_source_full_saved_sources
             WHERE CASE WHEN json_valid(record) THEN json_type(record,'$.persistWatch') IS NOT 'true' ELSE 1 END",
            [],
        )
        .checked("unavailable")?;
        let mut stmt = db
            .prepare(
                "SELECT plugin_id FROM ext_source_full_saved_sources ORDER BY plugin_id LIMIT 65",
            )
            .checked("unavailable")?;
        let ids = stmt
            .query_map([], |row| row.get::<_, String>(0))
            .checked("unavailable")?
            .collect::<rusqlite::Result<Vec<_>>>()
            .checked("unavailable")?;
        if ids.len() > 64 {
            return Err(fail("resource_limit"));
        }
        Ok(ids)
    }

    fn restore_saved_watch(
        &self,
        id: &str,
        home: &std::path::Path,
    ) -> Result<Option<f::PackageQuery>> {
        let saved_record = {
            let host = self.full.lock().checked("unavailable")?;
            // A manual activation may have won the gate during backoff.
            if host.active.contains_key(id) {
                return Ok(None);
            }
            host.saved_watch(id)?
        };
        let Some(record) = saved_record else {
            return Ok(None);
        };
        let restore =
            decode::<SavedWatch>(&record).and_then(|saved| self.restore_watch(id, &saved, home));
        match restore {
            Ok(query) => Ok(Some(query)),
            Err(error)
                if matches!(
                    error.code,
                    "grant_revoked"
                        | "not_found"
                        | "invalid_record"
                        | "permission_denied"
                        | "publisher_untrusted"
                        | "signature_invalid"
                ) =>
            {
                let host = self.full.lock().checked("unavailable")?;
                host.db()?.execute(
                    "DELETE FROM ext_source_full_saved_sources WHERE plugin_id=?1 AND record=?2",
                    params![id, record],
                ).checked("unavailable")?;
                Ok(None)
            }
            Err(error) => Err(error),
        }
    }

    fn restore_watch(
        &self,
        id: &str,
        saved: &SavedWatch,
        home: &std::path::Path,
    ) -> Result<f::PackageQuery> {
        let selected = self.full.lock().checked("unavailable")?.selection(id)?;
        if !saved.persist_watch
            || !selected.enabled
            || selected.digest != saved.digest
            || selected.epoch != saved.epoch
            || selected.revision != saved.revision
        {
            return Err(fail("grant_revoked"));
        }
        let query = f::PackageQuery {
            plugin_id: id.into(),
            digest: saved.digest.clone(),
        };
        let (package, path) = self.full_verified(&query)?;
        if (saved.grok && !crate::grok::supported(id, &saved.digest))
            || saved.native.is_some_and(|kind| {
                saved.grok
                    || super::native::kind(&query) != Some(kind)
                    || saved.path != home.join(kind.root())
            })
            || !can_persist_watch(&package.manifest)
            || package.manifest.publisher != saved.publisher
        {
            return Err(fail("grant_revoked"));
        }
        let lease = Lease {
            id: query.plugin_id.clone(),
            digest: query.digest.clone(),
            publisher: saved.publisher.clone(),
            epoch: selected.epoch,
            revision: selected.revision,
            publisher_revision: self.full_publisher_revision(&saved.publisher)?,
        };
        let grant = Grant {
            grok: saved.grok,
            native: saved.native,
            lease: lease.clone(),
            path: saved.path.clone(),
            device: saved.device,
            inode: saved.inode,
            created: Some(saved.created),
            unified: true,
            persist_watch: true,
            connection: saved.connection.clone().filter(|_| saved.grok),
        };
        let context = Context {
            package,
            path,
            before: selected,
            lease: lease.clone(),
            preflight: true,
            id: uuid::Uuid::new_v4().to_string(),
            resource: uuid::Uuid::new_v4().to_string(),
            source: None,
        };
        self.full_check(&context)?;
        let mut host = self.full.lock().checked("unavailable")?;
        let db = self.db.lock()?;
        if publisher_ticket(&db, &context.package, false)?.as_ref() != Some(&saved.publisher_ticket)
            || self.full_publisher_revision(&saved.publisher)? != lease.publisher_revision
            || host.selection(id)? != context.before
            || host.active.contains_key(id)
            || !legacy::read_file(&host.root.join("selected").join(id), 64)
                .is_ok_and(|bytes| bytes == saved.digest.as_bytes())
        {
            return Err(fail("grant_revoked"));
        }
        runtime::stamp(&grant)?;
        host.active.insert(id.into(), lease);
        host.grants.insert(id.into(), grant);
        Ok(query)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use local_agent_core::{Store, StoreWriter, providers::vault::MemoryVault};

    #[tokio::test]
    async fn startup_recovers_when_the_shared_writer_outlasts_the_first_attempt() {
        let root = tempfile::tempdir().unwrap();
        let writer = StoreWriter::new(Store::open(root.path()).unwrap());
        let manager = Arc::new(Manager::with_control_writer(
            root.path(),
            Arc::new(MemoryVault::default()),
            writer.clone(),
        ));
        let (ready, acquired) = tokio::sync::oneshot::channel();
        let hold = tokio::task::spawn_blocking(move || {
            let _writer = writer.lock().unwrap();
            ready.send(()).unwrap();
            std::thread::sleep(std::time::Duration::from_millis(450));
        });
        acquired.await.unwrap();
        manager
            .restore_saved_sources(crate::plugin_host::intake::Intake::new(true), root.path())
            .await
            .unwrap();
        hold.await.unwrap();
    }

    #[tokio::test]
    async fn restore_stops_if_a_retry_observes_revocation() {
        let mut calls = 0;
        let result: Result<()> = retry_restore(|| {
            calls += 1;
            std::future::ready(Err(fail(if calls == 1 { "busy" } else { "grant_revoked" })))
        })
        .await;
        assert_eq!(result.unwrap_err().code, "grant_revoked");
        assert_eq!(calls, 2);
    }
}
