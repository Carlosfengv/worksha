//! Claude and Codex retain their original bounded JSONL parser and index cache.
use super::source_plugins::{ConversationWindow, ReadOnlySessionSource, SourceContext, SourceScan};
use super::*;
use crate::plugin::{BuiltinPlugin, PluginDescriptor, PluginError, PluginResources};
mod segments;
mod subagents;
pub(super) use segments::Segment;
pub(super) use subagents::SubagentFiles;

pub(super) fn compressed(path: &Path) -> bool {
    path.file_name()
        .is_some_and(|n| n.as_encoded_bytes().ends_with(b".jsonl.zst"))
}

fn indexed_jsonl(
    agent: &str,
    path: &Path,
    stamp: FileStamp,
    title_stamp: Option<FileStamp>,
    subagents: SubagentFiles,
    parsed: parser::Parsed,
) -> IndexedFile {
    IndexedFile {
        model_usage: None,
        fact_calls: super::domain_facts::CallIndex::new(&parsed.calls),
        activity_messages: parsed.activity_messages.into(),
        context: parsed.context.usage_summary(),
        native_products: parsed.summary.agent_products.clone(),
        native_unknown_non_calls: parsed.unknown_non_calls,
        agent: agent.into(),
        path: path.into(),
        stamp,
        title_stamp,
        subagents,
        database_revision: None,
        segments: Default::default(),
        summary: parsed.summary,
        calls: Arc::new(parsed.calls),
        writes: parsed.writes,
        output_images: parsed.output_images,
        skill_index: parsed.skill_index.into(),
        deliveries: parsed.deliveries,
        deliverable_writes: parsed.deliverable_writes,
    }
}

pub(super) struct JsonlSource(pub &'static str);
impl BuiltinPlugin for JsonlSource {
    fn descriptor(&self) -> PluginDescriptor {
        source_plugins::descriptor(
            self.0,
            if self.0 == "claude" {
                "io.localagent.builtin.source.claude"
            } else {
                "io.localagent.builtin.source.codex"
            },
        )
    }
    fn prepare(&self) -> Result<PluginResources, PluginError> {
        Ok(PluginResources::default())
    }
}

fn discover(context: &SourceContext<'_>, agent: &str) -> NativeResult<(Vec<PathBuf>, usize, bool)> {
    let mut paths = vec![];
    let mut skipped = 0;
    let mut read_error = false;
    let mut found_roots = 0;
    for root in roots(context.home, agent) {
        context.check()?;
        match fs::symlink_metadata(&root) {
            Ok(_) => found_roots += 1,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(_) => {
                read_error = true;
                continue;
            }
        }
        if !safe_path(context.home, &root) {
            skipped += 1;
            read_error = true;
            continue;
        }
        collect(
            &root,
            agent == "codex",
            if agent == "claude" { 1 } else { 3 },
            &mut paths,
            &mut skipped,
            &mut read_error,
        );
    }
    read_error |= found_roots == 0;
    // A compressor can leave both names visible while writing the archive.
    // Never replay the two representations as separate rollout segments.
    if agent == "codex" {
        paths.retain(|p| {
            !compressed(p)
                || fs::symlink_metadata(p.with_extension(""))
                    .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
        });
    }
    paths.sort();
    Ok((paths, skipped, read_error))
}

// Only use paths rediscovered under the active adapter's registered roots.
// No saved path or session id is ever opened as a filename.
pub(super) fn saved_files(
    ctx: &SourceContext<'_>,
    agent: &str,
    ids: &HashSet<&str>,
) -> NativeResult<Vec<SessionSummary>> {
    let Some(cache) = ctx.storage else {
        return Ok(vec![]);
    };
    let keys = cache.saved_keys(agent, ids);
    if keys.is_empty() {
        return Ok(vec![]);
    }
    let (paths, _, _) = discover(ctx, agent)?;
    let mut budget = 10_000;
    let mut rows = Vec::new();
    for path in paths {
        let Some(id) = keys.get(&storage::path_key(&path)) else {
            continue;
        };
        ctx.check()?;
        let Some(stamp) = stamp(&path) else { continue };
        let subs = if agent == "claude" {
            SubagentFiles::discover(ctx.home, &path, &mut budget)
        } else {
            SubagentFiles::default()
        };
        if let Some(saved) = cache.saved_summary(agent, &path, stamp, &subs)
            && saved.id == *id
            && !saved.project_hidden
            && parser::open_transcript(ctx.home, &path).is_ok()
            && subs.readable(ctx.home)
        {
            rows.push(saved);
        }
    }
    Ok(rows)
}

// Only decode the local cache in parallel. Discovery, consent, native file
// access, ordering and publication remain on the scan thread. A changed stamp
// invalidates the prefetched row before the normal readability check.
fn cold_page(
    cache: &storage::Cache,
    paths: &[PathBuf],
    retained: &HashSet<PathBuf>,
) -> HashMap<PathBuf, (FileStamp, storage::Lookup)> {
    let workers = std::thread::available_parallelism()
        .map_or(1, usize::from)
        .min(4);
    std::thread::scope(|scope| {
        let mut jobs = Vec::new();
        for chunk in paths.chunks(paths.len().div_ceil(workers).max(1)) {
            let job = std::thread::Builder::new().spawn_scoped(scope, move || {
                let mut rows = Vec::new();
                for path in chunk {
                    if !retained.contains(path)
                        && let Some(stamp) = stamp(path)
                    {
                        let row = cache.lookup(
                            "codex",
                            path,
                            path,
                            stamp,
                            &SubagentFiles::default(),
                            None,
                        );
                        rows.push((path.clone(), (stamp, row)));
                    }
                }
                rows
            });
            if let Ok(job) = job {
                jobs.push(job);
            }
        }
        jobs.into_iter()
            .flat_map(|job| job.join().unwrap_or_default())
            .collect()
    })
}

impl ReadOnlySessionSource for JsonlSource {
    fn agent(&self) -> &'static str {
        self.0
    }
    fn mcp_config(
        &self,
        context: &SourceContext<'_>,
        phase: super::mcp::ConfigPhase,
        scope: &mut super::mcp::ConfigScope<'_>,
        inventory: &mut super::mcp::Inventory,
    ) -> NativeResult<()> {
        context.check()?;
        use super::mcp::{ConfigPhase, config_sources};
        match (self.0, phase) {
            ("claude", ConfigPhase::Global) => {
                config_sources::claude_global(context, scope, inventory)
            }
            ("claude", ConfigPhase::Projects) => {
                config_sources::claude_projects(context, scope, inventory)
            }
            ("codex", ConfigPhase::Global) => inventory.codex_global(context.home),
            ("codex", ConfigPhase::Projects) => {
                config_sources::codex_projects(context, scope, inventory)
            }
            _ => {}
        }
        Ok(())
    }
    fn memory(
        &self,
        context: &SourceContext<'_>,
        agent: &str,
        selected: Option<&str>,
        projects: &std::collections::BTreeSet<String>,
    ) -> NativeResult<super::MemorySnapshot> {
        super::memory::read(context, agent, self.0, selected, projects)
    }
    fn scan(
        &self,
        context: &SourceContext<'_>,
        previous: &HashMap<PathBuf, IndexedFile>,
    ) -> NativeResult<SourceScan> {
        let agent = self.0;
        context.check()?;
        let (paths, mut skipped, mut read_error) = discover(context, agent)?;
        // Each project shares a small title index. Consult it lazily when
        // a new transcript or a changed title file needs the mapping.
        let mut title_files = HashMap::new();
        let mut title_stamps = HashMap::new();
        context.progress(paths.len(), 0)?;
        let retain: Option<HashSet<_>> = previous.is_empty().then(|| {
            let mut newest: Vec<_> = paths
                .iter()
                .filter_map(|p| stamp(p).map(|s| (s.1, p)))
                .collect();
            newest.sort_unstable();
            newest.into_iter().rev().take(8).map(|(_, p)| p).collect()
        });
        let mut files = if agent == "codex"
            && previous.is_empty()
            && let Some(cache) = context.storage
        {
            cache.merged_files(&paths)
        } else {
            previous.clone()
        };
        let mut projects = parser::ProjectCache::default();
        let mut seen = HashSet::new();
        let mut revision_delta = 0;
        let mut scanned = 0;
        let mut subagent_budget = 10_000;
        let retained = segments::retain_unchanged(context, &paths, &mut files);
        if previous.is_empty()
            && !files.is_empty()
            && let Some(cache) = context.storage
        {
            cache.record_merged_restore(files.len());
        }
        revision_delta += u64::from(previous.len() != files.len());
        const PAGE: usize = 64;
        let cold = context
            .storage
            .filter(|_| agent == "codex" && previous.is_empty() && paths.len() >= PAGE);
        let mut page = HashMap::new();
        for (offset, path) in paths.iter().enumerate() {
            context.check()?;
            if let Some(cache) = cold
                && offset % PAGE == 0
            {
                page = cold_page(
                    cache,
                    &paths[offset..paths.len().min(offset + PAGE)],
                    &retained,
                );
                context.check()?;
            }
            seen.insert(path.clone());
            if retained.contains(path) {
                scanned += 1;
                context.progress(paths.len(), scanned)?;
                continue;
            }
            let Some(stamp) = stamp(path) else {
                read_error = true;
                continue;
            };
            let mut subagents = if agent == "claude" {
                SubagentFiles::discover(context.home, path, &mut subagent_budget)
            } else {
                SubagentFiles::default()
            };
            if !files.contains_key(path)
                && let Some(cache) = context.storage
            {
                let cached = page
                    .remove(path)
                    .filter(|(prior, _)| *prior == stamp)
                    .map(|(_, row)| row)
                    .unwrap_or_else(|| cache.lookup(agent, path, path, stamp, &subagents, None));
                match cached {
                    storage::Lookup::Hit(old)
                        if parser::open_transcript(context.home, path).is_ok()
                            && subagents.readable(context.home) =>
                    {
                        files.insert(path.clone(), *old);
                        revision_delta += 1;
                    }
                    storage::Lookup::Evicted => {
                        skipped += 1;
                        scanned += 1;
                        context.progress(paths.len(), scanned)?;
                        continue;
                    }
                    _ => (),
                }
            }
            let title_path = if agent == "codex" {
                context.home.join(".codex/session_index.jsonl")
            } else {
                path.with_file_name("sessions-index.json")
            };
            let title_stamp = *title_stamps.entry(title_path.clone()).or_insert_with(|| {
                let stamp = super::stamp(&title_path);
                if stamp.is_none() && !matches!(fs::symlink_metadata(&title_path),Err(e) if e.kind()==std::io::ErrorKind::NotFound) {
                    read_error = true;
                }
                stamp
            });
            let old = files.get(path);
            let unchanged = old.is_some_and(|f| f.stamp == stamp && f.subagents == subagents);
            let renamed = old.is_some_and(|f| f.title_stamp != title_stamp);
            let titles = (title_stamp.is_some() && (!unchanged || renamed)).then(|| {
                let (titles, error) = title_files.entry(title_path).or_insert_with(|| {
                    native_titles(context.home, agent, std::slice::from_ref(path))
                });
                read_error |= *error;
                &*titles
            });
            // A removed override needs the original title from the transcript.
            let unchanged = unchanged
                && !(renamed
                    && old.is_some_and(|f| {
                        f.title_stamp.is_some()
                            && f.summary.title_source == "native_title"
                            && titles.and_then(|t| t.get(&f.summary.native_id)).is_none()
                    }));
            if !unchanged {
                let parsed = context
                    .index_cache
                    .lock()
                    .map_err(|_| NativeError::new("unavailable", "原生索引缓存不可用"))?
                    .parse(
                        context.home,
                        path,
                        agent,
                        retain.as_ref().is_none_or(|paths| paths.contains(path)),
                        &mut projects,
                    );
                context.check()?;
                match parsed {
                    Ok(mut parsed) => {
                        subagents.append_usage(context, &mut parsed)?;
                        if let Some(old) = files.get(path)
                            && old.summary.project_path == parsed.summary.project_path
                        {
                            parsed.summary.project_id = old.summary.project_id.clone();
                            parsed.summary.project_root = old.summary.project_root.clone();
                            if let Some(id) = &parsed.summary.project_id {
                                for write in &mut parsed.writes {
                                    write.project_id = id.clone();
                                }
                            }
                        }
                        if let Some(title) = titles.and_then(|t| t.get(&parsed.summary.native_id)) {
                            parsed.summary.title = title.clone();
                            parsed.summary.title_source = "native_title".into();
                            for call in &mut parsed.calls {
                                call.session_title = title.clone();
                            }
                        }
                        files.insert(
                            path.clone(),
                            indexed_jsonl(agent, path, stamp, title_stamp, subagents, parsed),
                        );
                        revision_delta += 1;
                    }
                    Err(error) => {
                        let safe = safe_path(context.home, path)
                            && fs::symlink_metadata(path).is_ok_and(|meta| {
                                #[cfg(unix)]
                                {
                                    use std::os::unix::fs::MetadataExt;
                                    meta.is_file() && meta.nlink() == 1
                                }
                                #[cfg(not(unix))]
                                {
                                    meta.is_file()
                                }
                            });
                        if safe && !compressed(path) && error.code != "unauthorized" {
                            if let Some(old) = files.get_mut(path)
                                && !old.summary.partial
                            {
                                old.summary.partial = true;
                                revision_delta += 1;
                            }
                        } else if files.remove(path).is_some() {
                            revision_delta += 1;
                        }
                        skipped += 1;
                        read_error = true;
                    }
                }
            } else if renamed && let Some(file) = files.get_mut(path) {
                file.title_stamp = title_stamp;
                if let Some(title) = titles.and_then(|t| t.get(&file.summary.native_id))
                    && file.summary.title != *title
                {
                    file.summary.title = title.clone();
                    file.summary.title_source = "native_title".into();
                    for call in Arc::make_mut(&mut file.calls) {
                        call.session_title = title.clone();
                    }
                }
                revision_delta += 1;
            }
            scanned += 1;
            context.progress(paths.len(), scanned)?;
        }
        if !read_error {
            let before = files.len();
            files.retain(|path, _| seen.contains(path));
            revision_delta += u64::from(before != files.len());
        }
        if agent == "codex" {
            let failures = segments::merge(context, &mut files)?;
            skipped += failures;
            read_error |= failures > 0;
        }
        let catalog = Catalog {
            sources: vec![],
            files,
            route_projects: Default::default(),
            revision: 0,
            as_of: String::new(),
        };
        let unique = unique_files(&catalog);
        let count = unique.len();
        let partial = unique.iter().filter(|f| f.summary.partial).count();
        let partial_sessions_only = partial > 0 && !read_error && skipped == 0;
        read_error |= partial > 0;
        skipped = skipped.max(partial);
        let mut versions: Vec<_> = unique
            .iter()
            .filter_map(|f| f.summary.agent_version.clone())
            .collect();
        versions.sort();
        versions.dedup();
        Ok(SourceScan {
            files: catalog.files,
            total: paths.len(),
            scanned,
            count,
            skipped,
            partial_sessions_only,
            error: read_error.then(|| {
                if partial_sessions_only {
                    format!(
                        "有 {partial} 个会话仅部分读取，已保留其余记录。打开对应会话可查看原因。"
                    )
                } else {
                    "部分来源不可读或超出读取限制，已保留可读取的会话；未扫描其他位置。".into()
                }
            }),
            versions,
            revision_delta,
            verified_route_projects: None,
        })
    }

    fn conversation(
        &self,
        context: &SourceContext<'_>,
        indexed: &IndexedFile,
        page_cursor: Option<&str>,
        anchor: Option<&str>,
    ) -> NativeResult<Conversation> {
        read_conversation(context, indexed, page_cursor, anchor)
    }
}

fn read_conversation(
    context: &SourceContext<'_>,
    indexed: &IndexedFile,
    page_cursor: Option<&str>,
    anchor: Option<&str>,
) -> NativeResult<Conversation> {
    context.check()?;
    let current_stamp = stamp(&indexed.path)
        .ok_or_else(|| NativeError::new("not_found", "原生会话文件已不可读取"))?;
    let (snapshot_bytes, expected_hash, offset) = if let Some(value) = page_cursor {
        let (revision, _) = value
            .rsplit_once(':')
            .ok_or_else(|| NativeError::new("invalid_input", "分页位置无效"))?;
        let (size, hash) = revision
            .split_once('-')
            .ok_or_else(|| NativeError::new("invalid_input", "分页位置无效"))?;
        let size: u64 = size
            .parse()
            .map_err(|_| NativeError::new("invalid_input", "分页位置无效"))?;
        if hash.len() != 64 || !hash.bytes().all(|c| c.is_ascii_hexdigit()) {
            return Err(NativeError::new("invalid_input", "分页位置无效"));
        }
        if indexed.segments.is_empty() && size > current_stamp.0 {
            return Err(NativeError::new(
                "stale_snapshot",
                "会话文件已缩短，请刷新后继续阅读",
            ));
        }
        (size, Some(hash), cursor(Some(value), revision)?)
    } else {
        (current_stamp.0, None, 0)
    };
    let history = matches!(context.window, ConversationWindow::MemoryHistory);
    if history && indexed.segments.is_empty() && indexed.stamp != current_stamp {
        return Err(NativeError::new(
            "stale_snapshot",
            "历史来源已变化，请重新索引",
        ));
    }
    let mut parsed = if !indexed.segments.is_empty() {
        parser::parse_segments(
            context,
            &indexed.segments,
            &indexed.summary.native_id,
            Some(parser::Window { offset, anchor }),
            expected_hash.map(|_| snapshot_bytes),
        )?
    } else if matches!(context.window, ConversationWindow::MemoryHistory) {
        let parsed = parser::parse_memory_history(
            context.home,
            &indexed.path,
            &indexed.agent,
            snapshot_bytes,
        )?;
        if parsed.summary.id != indexed.summary.id
            || parsed.summary.project_path != indexed.summary.project_path
        {
            return Err(NativeError::new("stale_snapshot", "会话身份或项目已变化"));
        }
        parsed
    } else if let ConversationWindow::Journal(range) = &context.window {
        let mut parsed = parser::parse_journal(
            context.home,
            &indexed.path,
            &indexed.agent,
            range.clone(),
            snapshot_bytes,
        )?;
        if parsed.summary.id != indexed.summary.id {
            return Err(NativeError::new("stale_snapshot", "会话身份已变化"));
        }
        parsed.events.retain(|event| event.text.is_some());
        parsed.total = parsed.events.len();
        parsed.end = parsed.total;
        parsed
    } else if matches!(context.window, ConversationWindow::MemoryTail)
        && indexed.agent == "codex"
        && expected_hash.is_some()
    {
        parser::parse_memory_tail(context.home, &indexed.path, offset, snapshot_bytes)?
    } else {
        parser::parse_snapshot(
            context.home,
            &indexed.path,
            &indexed.agent,
            Some(parser::Window {
                offset,
                anchor: anchor.filter(|id| !subagents::is_response_id(&indexed.summary.id, id)),
            }),
            snapshot_bytes,
        )?
    };
    if expected_hash.is_some_and(|hash| hash != parsed.fingerprint) {
        return Err(NativeError::new(
            "stale_snapshot",
            "会话历史内容已改写，请刷新后继续阅读",
        ));
    }
    if indexed.agent == "codex"
        && !history
        && !matches!(context.window, ConversationWindow::Journal(_))
    {
        codex_attribution::conversation(&mut parsed, indexed);
    }
    if !indexed.subagents.is_empty()
        && current_stamp == indexed.stamp
        && snapshot_bytes == indexed.stamp.0
    {
        parsed.summary.model_calls = indexed.summary.model_calls;
        parsed.summary.usage = indexed.summary.usage.clone();
        parsed.summary.usage_quality = indexed.summary.usage_quality;
        parsed.summary.cache_ratio = indexed.summary.cache_ratio;
        parsed.summary.cache_samples = indexed.summary.cache_samples;
        parsed.summary.partial |= indexed.summary.partial;
    }
    parsed.summary.project_id = indexed.summary.project_id.clone();
    parsed.summary.project_root = indexed.summary.project_root.clone();
    if indexed.summary.title_source == "native_title" {
        parsed.summary.title = indexed.summary.title.clone();
        parsed.summary.title_source = "native_title".into();
    }
    context.check()?;
    let changed = stamp(&indexed.path)
        .is_none_or(|after| after != current_stamp || after.0 > snapshot_bytes)
        || (!indexed.segments.is_empty() && parsed.snapshot_bytes < indexed.summary.disk_bytes);
    if history && changed && indexed.segments.is_empty() {
        return Err(NativeError::new("stale_snapshot", "读取时历史来源已变化"));
    }
    let mut warnings = parsed.warnings;
    if changed {
        warnings.push("原文件仍在更新，分页保持当前快照；刷新对话后查看新增记录。".into());
    }
    Ok(Conversation {
        context: parsed.context,
        session: parsed.summary,
        total: parsed.total,
        items: parsed.events,
        next_cursor: (parsed.end < parsed.total).then(|| {
            format!(
                "{}-{}:{}",
                parsed.snapshot_bytes, parsed.fingerprint, parsed.end
            )
        }),
        as_of: now(),
        coverage: if changed || !warnings.is_empty() {
            "partial"
        } else {
            "native_history"
        },
        warnings,
    })
}
