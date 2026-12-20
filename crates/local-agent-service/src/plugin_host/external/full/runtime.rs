//! One bounded worker lifecycle per job. No optional-store mutex crosses an await.
use super::super::{
    Checked, ErrorCategory, Manager, Result, fail, fail_with, package as legacy,
    transport::{
        ExchangePolicy, ExchangeWait, HostCallHandler, HostCallPolicy, WorkerErrorPolicy,
        WorkerProcess, monitor_rss,
    },
};
use super::{
    package,
    store::{Grant, Installed, Lease, Selection},
};
use local_agent_core::{
    domain as d,
    plugin::{external as common, full as f},
};
use serde_json::{Value, json};
use std::{collections::BTreeSet, path::PathBuf, sync::Arc, time::Duration};

pub(in crate::plugin_host::external) const BASE_FUEL: u64 = 100_000_000;

// Both host optimizations require a byte-for-byte match with a bundled package.
pub(super) fn bundled_signer(id: &str, key: &str) -> bool {
    SOURCES
        .get(id)
        .is_some_and(|source| source["signingKey"] == key)
}

static SOURCES: std::sync::LazyLock<serde_json::Map<String, Value>> =
    std::sync::LazyLock::new(|| {
        serde_json::from_str(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../sdk/plugins/bundled-sources.json"
        )))
        .unwrap_or_default()
    });
pub(super) fn bundled_source(digest: &str) -> Option<&'static str> {
    SOURCES
        .iter()
        .find_map(|(id, source)| (source["digest"].as_str() == Some(digest)).then_some(id.as_str()))
}

// The bundled history reader decodes the entire JSONL frame before returning
// its first page. Charge once for the host-measured input, never per cursor.
// An uploaded source with the same name must not inherit this allowance.
pub(in crate::plugin_host::external) fn history_fuel(digest: &str, bytes: u64) -> u64 {
    let budget = bytes.min(common::MAX_SOURCE) * 320;
    if budget > BASE_FUEL && bundled_source(digest).is_some() {
        budget
    } else {
        BASE_FUEL
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct FileStamp {
    device: u64,
    inode: u64,
    bytes: u64,
    modified: i64,
    modified_ns: i64,
    changed: i64,
    changed_ns: i64,
}
impl FileStamp {
    pub(super) fn expired(&self, seconds: u32) -> bool {
        let now = chrono::Utc::now().timestamp();
        self.modified > now.saturating_add(2)
            || now.saturating_sub(self.modified) > i64::from(seconds)
    }
}
pub(super) fn stamp(grant: &Grant) -> Result<FileStamp> {
    use std::os::unix::fs::MetadataExt;
    let m = std::fs::symlink_metadata(&grant.path).checked("permission_denied")?;
    if (grant.directory() && !m.is_dir())
        || (!grant.directory() && (!m.is_file() || m.nlink() != 1))
        || m.file_type().is_symlink()
        || m.dev() != grant.device
        || m.ino() != grant.inode
        || (grant.persist_watch
            && (grant.created.is_none()
                || m.created().ok() != grant.created
                || grant.path.canonicalize().ok().as_ref() != Some(&grant.path)))
        || m.len() > common::MAX_SOURCE
    {
        return Err(fail("grant_revoked"));
    }
    Ok(FileStamp {
        device: m.dev(),
        inode: m.ino(),
        bytes: m.len(),
        modified: m.mtime(),
        modified_ns: m.mtime_nsec(),
        changed: m.ctime(),
        changed_ns: m.ctime_nsec(),
    })
}
#[derive(Clone)]
pub(super) struct SourceData {
    pub text: Arc<String>,
    pub revision: String,
    pub stamp: FileStamp,
    pub source_fingerprint: Option<String>,
    pub grant: Grant,
}
pub(super) fn fingerprint(grant: &Grant) -> Result<String> {
    match grant.native {
        Some(kind) => super::native::fingerprint(&grant.path, kind),
        None if grant.grok => crate::grok::history::fingerprint(&grant.path),
        None => Err(fail("unsupported")),
    }
}
pub(super) fn load_source(grant: &Grant) -> Result<SourceData> {
    let before = stamp(grant)?;
    let (bytes, source_fingerprint) = if grant.directory() {
        if !grant.unified {
            return Err(fail("permission_denied"));
        }
        let fp = fingerprint(grant)?;
        let bytes = match grant.native {
            Some(kind) => super::native::snapshot(&grant.path, kind, &fp)?,
            None => crate::grok::history::snapshot(&grant.path)?,
        };
        if fingerprint(grant)? != fp {
            return Err(fail("stale_snapshot"));
        }
        (bytes, Some(fp))
    } else {
        (
            legacy::read_granted_file(&grant.path, common::MAX_SOURCE, grant.device, grant.inode)?,
            None,
        )
    };
    if before != stamp(grant)? {
        return Err(fail("stale_snapshot"));
    }
    let revision = legacy::hash(&bytes);
    Ok(SourceData {
        text: Arc::new(String::from_utf8(bytes).checked("invalid_input")?),
        revision,
        stamp: before,
        source_fingerprint,
        grant: grant.clone(),
    })
}
/// Complete transport and complete historical coverage are separate facts.
pub(super) fn verify_live_frame(source: &SourceData, published_records: usize) -> Result<()> {
    let mut lines = source.text.lines();
    let header = lines
        .next()
        .filter(|v| v.len() <= 256)
        .ok_or(fail("stale_snapshot"))?;
    let footer = lines
        .next_back()
        .filter(|v| v.len() <= 128)
        .ok_or(fail("stale_snapshot"))?;
    let head: Value = serde_json::from_str(header).checked("stale_snapshot")?;
    let tail: Value = serde_json::from_str(footer).checked("stale_snapshot")?;
    if !source.text.ends_with('\n')
        || head["snapshot"]
            .as_str()
            .is_none_or(|id| id.is_empty() || id.len() > 64)
        || tail["commit"] != head["snapshot"]
        || head["records"].as_u64() != Some(published_records as u64)
        || lines.count() != published_records
    {
        return Err(fail("stale_snapshot"));
    }
    Ok(())
}
#[derive(Clone)]
pub(super) struct Context {
    pub package: Installed,
    pub path: PathBuf,
    pub before: Selection,
    pub lease: Lease,
    pub preflight: bool,
    pub id: String,
    pub resource: String,
    pub source: Option<SourceData>,
}
impl Context {
    fn invocation(&self) -> Result<d::Invocation> {
        let source = self
            .package
            .manifest
            .source
            .as_ref()
            .ok_or(fail("invalid_record"))?;
        Ok(d::Invocation {
            invocation_id: self.id.clone(),
            provider_key: format!(
                "{}:domain.session-source@1:{}",
                self.package.manifest.id, source.id
            ),
            implementation_identity: self.package.digest.clone(),
            epoch: self.lease.epoch.into(),
            grant_revision: self.lease.revision.into(),
            catalog_revision: 1u64.into(),
            resource_ref: self.resource.clone(),
            deadline_ms: Some(30_000u64.into()),
            budget: d::Budget {
                batch_items: 256,
                max_records: 4096u64.into(),
                max_document_bytes: 10_485_760u64.into(),
            },
        })
    }
}
pub(super) enum Job {
    Preflight,
    Scan,
    Conversation {
        native_id: String,
        cursor: Option<String>,
        anchor: Option<String>,
        source_revision: String,
    },
}
pub(super) enum Output {
    Ready,
    Facts(d::facts::FactSnapshot),
    Conversation(d::ConversationPage),
}
impl Manager {
    pub(super) fn full_verified(&self, q: &f::PackageQuery) -> Result<(Installed, PathBuf)> {
        self.ensure_running()?;
        let (p, path) = {
            let host = self.full.lock().checked("unavailable")?;
            let p = host.installed(q)?;
            let path = host.package_path(&p);
            (p, path)
        };
        let checked = package::inspect(&legacy::read_file(&path, legacy::MAX_ARCHIVE)?)?;
        if checked.digest != p.digest
            || checked.manifest != p.manifest
            || checked.signing_key != p.signing_key
        {
            return Err(fail("signature_invalid"));
        }
        if !self.full_trusted(&p)? {
            return Err(fail("publisher_untrusted"));
        }
        Ok((p, path))
    }
    pub(super) fn full_check(&self, c: &Context) -> Result<()> {
        self.ensure_running()?;
        if !self.full_trusted(&c.package)? {
            return Err(fail("publisher_untrusted"));
        }
        if self.full_publisher_revision(&c.lease.publisher)? != c.lease.publisher_revision {
            return Err(fail("grant_revoked"));
        }
        let legacy_enabled: bool = self
            .db
            .lock()?
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM ext_host_selections WHERE plugin_id=?1 AND enabled=1)",
                [&c.lease.id],
                |r| r.get(0),
            )
            .checked("unavailable")?;
        if legacy_enabled {
            return Err(fail("capability_conflict"));
        }
        {
            let host = self.full.lock().checked("unavailable")?;
            let s = host.selection(&c.lease.id)?;
            if c.preflight {
                if s != c.before {
                    return Err(fail("grant_revoked"));
                }
            } else if !s.enabled
                || s.digest != c.lease.digest
                || s.epoch != c.lease.epoch
                || s.revision != c.lease.revision
                || host.active.get(&c.lease.id) != Some(&c.lease)
            {
                return Err(fail("grant_revoked"));
            }
            if c.source.as_ref().is_some_and(|_| {
                host.grants
                    .get(&c.lease.id)
                    .is_none_or(|g| g.lease != c.lease)
            }) {
                return Err(fail("grant_revoked"));
            }
        }
        self.full_check_files(c)
    }
    /// Lightweight filesystem-only check (selected marker + source file stamp)
    /// used during RPC wait without touching SQLite.
    fn full_check_files(&self, c: &Context) -> Result<()> {
        if !c.preflight {
            let marker = self
                .root
                .with_file_name("plugin-sources")
                .join("selected")
                .join(&c.lease.id);
            if !legacy::read_file(&marker, 64).is_ok_and(|bytes| bytes == c.lease.digest.as_bytes())
            {
                return Err(fail("grant_revoked"));
            }
        }
        if let Some(source) = &c.source {
            let current = stamp(&source.grant)?;
            // A live publisher may finish a new frame while its previous
            // immutable capture is being decoded. The file identity and
            // grant still have to match throughout the operation.
            let live = c
                .package
                .manifest
                .source
                .as_ref()
                .is_some_and(|s| s.max_age_seconds.is_some());
            if !live && current != source.stamp {
                return Err(fail("stale_snapshot"));
            }
        }
        Ok(())
    }
    async fn full_files_alive(self: &Arc<Self>, c: &Context) -> Result<()> {
        let manager = self.clone();
        let c = c.clone();
        super::super::run_sync(move || manager.full_check_files(&c)).await
    }
    async fn full_alive(self: &Arc<Self>, c: &Context) -> Result<()> {
        let manager = self.clone();
        let c = c.clone();
        super::super::run_sync(move || manager.full_check(&c)).await
    }
    pub(super) async fn full_run(self: &Arc<Self>, c: Context, job: Job) -> Result<Output> {
        let operation = match &job {
            Job::Preflight => None,
            Job::Scan => Some(super::super::diagnostics::Operation::FullScan),
            Job::Conversation { .. } => {
                Some(super::super::diagnostics::Operation::FullReadConversation)
            }
        };
        let mut observed =
            operation.map(|op| self.observe(&c.package.manifest.id, &c.package.digest, op));
        let result = self.full_run_inner(c, job).await;
        if let Some(observed) = &mut observed {
            observed.finish(&result);
        }
        result
    }
    async fn full_run_inner(self: &Arc<Self>, c: Context, job: Job) -> Result<Output> {
        let permit = self.workers.try_acquire().await?;
        let lease_rx = self.subscribe_lease_changes();
        self.full_alive(&c).await?;
        // Project only this invocation's copy. The live frame, revision, grant
        // and activity evidence remain attached to the original snapshot.
        let (c, job, projected) = if super::antigravity::enabled(&c) {
            super::super::run_sync(move || super::antigravity::project(c, job)).await?
        } else {
            (c, job, None)
        };
        let mut process = WorkerProcess::spawn(&c.path, &c.package.digest, None, lease_rx, permit)?;
        let pid = process.pid()?;
        let exchange_policy = ExchangePolicy {
            wait: ExchangeWait::WatchAndFilePoll {
                interval: Duration::from_millis(50),
            },
            max_sequence: None,
            host_calls: HostCallPolicy::Allow { max_calls: 128 },
            error_policy: WorkerErrorPolicy::WithStaleSnapshot,
        };
        struct FullHandler<'a>(&'a Context);
        impl HostCallHandler for FullHandler<'_> {
            async fn handle(&mut self, params: Value) -> Result<String> {
                full_host_call(self.0, &params)
            }
        }
        async fn step(
            manager: &Arc<Manager>,
            c: &Context,
            policy: &ExchangePolicy,
            process: &mut WorkerProcess,
            method: &str,
            params: Value,
        ) -> Result<Value> {
            manager.full_alive(c).await?;
            let mut handler = FullHandler(c);
            process
                .exchange_with_files(
                    policy,
                    method,
                    params,
                    || manager.full_alive(c),
                    || manager.full_files_alive(c),
                    &mut handler,
                )
                .await
        }
        let work = async {
            let init = common::Initialize {
                api_version: f::API_VERSION.into(),
                capabilities: c.package.manifest.capabilities.clone(),
                package_digest: c.package.digest.clone(),
                activation_epoch: c.lease.epoch.to_string(),
                grant_revision: c.lease.revision.to_string(),
                context_id: c.id.clone(),
                fuel: history_fuel(
                    &c.package.digest,
                    c.source.as_ref().map_or(0, |s| s.text.len() as u64),
                )
                .to_string(),
                max_memory_bytes: "134217728".into(),
                settings: Default::default(),
            };
            let init = serde_json::to_value(init).checked("invalid_input")?;
            if step(
                self,
                &c,
                &exchange_policy,
                &mut process,
                "plugin.initialize",
                init.clone(),
            )
            .await?
                != init
            {
                return Err(fail_with("incompatible_api", ErrorCategory::SchemaMismatch));
            }
            for method in ["plugin.prepare", "plugin.activate", "plugin.health"] {
                if step(self, &c, &exchange_policy, &mut process, method, json!({})).await?
                    != json!({"ready":true})
                {
                    return Err(fail_with("invalid_record", ErrorCategory::SchemaMismatch));
                }
            }
            let result = match job {
                Job::Preflight => Output::Ready,
                Job::Scan => {
                    let source = c.source.as_ref().ok_or(fail("permission_denied"))?;
                    let identity = d::facts::FactIdentity {
                        provider_key: c.invocation()?.provider_key,
                        source_id: c
                            .package
                            .manifest
                            .source_id()
                            .ok_or(fail("invalid_record"))?,
                        implementation_identity: c.package.digest.clone(),
                        epoch: c.lease.epoch.into(),
                        grant_revision: c.lease.revision.into(),
                        observed_at: chrono::Utc::now().to_rfc3339(),
                        evidence: d::facts::EvidenceLevel::SourceReported,
                    };
                    let mut publication = d::facts::publication::FactPublication::new(
                        identity,
                        c.package.manifest.product_ids(),
                        c.package.manifest.fact_kinds(),
                    )
                    .map_err(|_| fail_with("invalid_record", ErrorCategory::SchemaMismatch))?;
                    let mut cursor = None;
                    let mut cursors = BTreeSet::new();
                    let mut completed = None;
                    for _ in 0..32 {
                        let request = f::ScanRequest {
                            invocation: c.invocation()?,
                            source_id: c
                                .package
                                .manifest
                                .source_id()
                                .ok_or(fail("invalid_record"))?,
                            source_revision: source.revision.clone(),
                            cursor: cursor.clone(),
                        };
                        let page: f::ScanPage = serde_json::from_value(
                            step(
                                self,
                                &c,
                                &exchange_policy,
                                &mut process,
                                "domain.scan",
                                serde_json::to_value(request).checked("invalid_input")?,
                            )
                            .await?,
                        )
                        .checked_with("invalid_record", ErrorCategory::SchemaMismatch)?;
                        if let Some(batch) = page.batch {
                            if batch.source_revision != source.revision {
                                return Err(fail("stale_snapshot"));
                            }
                            publication.accept(batch).map_err(|e| fact_error(e.code))?;
                        } else if page.next_cursor.is_some() {
                            return Err(fail_with("invalid_record", ErrorCategory::SchemaMismatch));
                        }
                        if let Some(checkpoint) = page.checkpoint {
                            if page.next_cursor.is_some()
                                || checkpoint.source_revision != source.revision
                            {
                                return Err(fail("stale_snapshot"));
                            }
                            completed = Some(
                                publication
                                    .finish(&checkpoint)
                                    .map_err(|e| fact_error(e.code))?,
                            );
                            break;
                        }
                        let next = page.next_cursor.ok_or(fail("invalid_record"))?;
                        if next.is_empty() || next.len() > 256 || !cursors.insert(next.clone()) {
                            return Err(fail_with("invalid_record", ErrorCategory::SchemaMismatch));
                        }
                        cursor = Some(next);
                    }
                    Output::Facts(completed.ok_or(fail("resource_limit"))?)
                }
                Job::Conversation {
                    native_id,
                    cursor,
                    anchor,
                    source_revision,
                } => {
                    let source = c.source.as_ref().ok_or(fail("permission_denied"))?;
                    if source.revision != source_revision {
                        return Err(fail("stale_snapshot"));
                    }
                    let request = f::ConversationRequest {
                        invocation: c.invocation()?,
                        source_id: c
                            .package
                            .manifest
                            .source_id()
                            .ok_or(fail("invalid_record"))?,
                        source_revision,
                        native_id: native_id.clone(),
                        cursor: cursor.clone(),
                        anchor,
                    };
                    let mut page: d::ConversationPage = serde_json::from_value(
                        step(
                            self,
                            &c,
                            &exchange_policy,
                            &mut process,
                            "domain.read-conversation",
                            serde_json::to_value(request).checked("invalid_input")?,
                        )
                        .await?,
                    )
                    .checked_with("invalid_record", ErrorCategory::SchemaMismatch)?;
                    if let Some(window) = projected {
                        window.finish(&mut page)?;
                    }
                    if page.session_id != native_id
                        || page.events.len() > 40
                        || page.complete != page.next_cursor.is_none()
                        || page.next_cursor.as_ref().is_some_and(|v| {
                            v.is_empty() || v.len() > 256 || Some(v) == cursor.as_ref()
                        })
                        || (page.events.is_empty() && page.next_cursor.is_some())
                        || page
                            .events
                            .iter()
                            .any(|e| e.native_id.is_empty() || e.native_id.len() > 256)
                        || page
                            .events
                            .iter()
                            .map(|e| &e.native_id)
                            .collect::<BTreeSet<_>>()
                            .len()
                            != page.events.len()
                    {
                        return Err(fail_with("invalid_record", ErrorCategory::SchemaMismatch));
                    }
                    Output::Conversation(page)
                }
            };
            for method in ["plugin.deactivate", "plugin.dispose"] {
                if step(self, &c, &exchange_policy, &mut process, method, json!({})).await?
                    != json!({"ready":true})
                {
                    return Err(fail_with("invalid_record", ErrorCategory::SchemaMismatch));
                }
            }
            self.full_alive(&c).await?;
            Ok(result)
        };
        let monitored = async {
            tokio::select! {
                result = work => result,
                result = monitor_rss(pid) => Err(result.err().unwrap_or_else(|| fail_with("worker_crashed", ErrorCategory::WorkerCrashed))),
            }
        };
        let result = tokio::time::timeout(Duration::from_secs(30), monitored)
            .await
            .checked_with("deadline_exceeded", ErrorCategory::WorkerTimeout)
            .and_then(|r| r);
        process.finish(result, Duration::from_secs(1)).await
    }
}
fn fact_error(code: d::ErrorCode) -> super::super::Error {
    match code {
        d::ErrorCode::ResourceLimit => {
            fail_with("resource_limit", ErrorCategory::WorkerResourceLimit)
        }
        d::ErrorCode::StaleSnapshot => fail_with("stale_snapshot", ErrorCategory::Conflict),
        d::ErrorCode::Unavailable => fail_with("unavailable", ErrorCategory::Unavailable),
        _ => fail_with("invalid_record", ErrorCategory::SchemaMismatch),
    }
}
fn full_host_call(c: &Context, params: &Value) -> Result<String> {
    if params["contextId"] != c.id || params["method"] != "source.read" || c.preflight {
        return Err(fail_with(
            "permission_denied",
            ErrorCategory::PermissionDenied,
        ));
    }
    let chunk: common::ReadChunk = serde_json::from_str(
        params["payload"]
            .as_str()
            .ok_or_else(|| fail_with("invalid_record", ErrorCategory::SchemaMismatch))?,
    )
    .checked_with("invalid_record", ErrorCategory::SchemaMismatch)?;
    let source = c.source.as_ref().ok_or(fail("permission_denied"))?;
    let offset = super::super::broker::decimal_u64(&chunk.offset)? as usize;
    if chunk.context_id != c.id
        || chunk.source_ref != c.resource
        || chunk.max_bytes == 0
        || chunk.max_bytes as usize > common::MAX_CHUNK
        || offset > source.text.len()
        || !source.text.is_char_boundary(offset)
    {
        return Err(fail_with(
            "permission_denied",
            ErrorCategory::PermissionDenied,
        ));
    }
    let mut end = offset
        .saturating_add(chunk.max_bytes as usize)
        .min(source.text.len());
    while end > offset && !source.text.is_char_boundary(end) {
        end -= 1;
    }
    if end == offset && offset < source.text.len() {
        return Err(fail_with(
            "resource_limit",
            ErrorCategory::WorkerResourceLimit,
        ));
    }
    let chunk = common::SourceChunk {
        text: source.text[offset..end].into(),
        next_offset: end.to_string(),
        complete: end == source.text.len(),
        source_revision: source.revision.clone(),
    };
    serde_json::to_string(&chunk).checked_with("invalid_record", ErrorCategory::SchemaMismatch)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_fuel_is_bounded_and_requires_the_exact_bundled_package() {
        let digest = legacy::hash(include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../src-tauri/resources/antigravity.laplug"
        )));
        assert_eq!(
            bundled_source(&digest),
            Some("net.worksha.antigravity.source")
        );
        assert_eq!(bundled_source("net.worksha.antigravity.source"), None);
        assert_eq!(history_fuel(&digest, 0), BASE_FUEL);
        assert_eq!(history_fuel(&digest, 64 * 1024), BASE_FUEL);
        assert!(history_fuel(&digest, 700 * 1024) > BASE_FUEL);
        assert_eq!(
            history_fuel(&digest, u64::MAX),
            history_fuel(&digest, common::MAX_SOURCE)
        );
        assert_eq!(history_fuel(&"0".repeat(64), u64::MAX), BASE_FUEL);
    }
}
