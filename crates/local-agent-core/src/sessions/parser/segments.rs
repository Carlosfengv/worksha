//! A Codex rollout may resume in a new file with the same thread ID.
//! Replay its ordered segments through one builder so tool results, turns,
//! response IDs and detail-page anchors share the same identity space.
use super::{
    Builder, JournalRead, NativeError, NativeResult, PAGE, Parsed, Usage, Window, index::Records,
    open_transcript,
};
use crate::sessions::{
    jsonl::Segment,
    source_plugins::{ConversationWindow, SourceContext},
    stamp,
};
use sha2::{Digest, Sha256};
use std::collections::HashSet;

pub(in crate::sessions) fn parse_segments(
    ctx: &SourceContext<'_>,
    segments: &[Segment],
    id: &str,
    window: Option<Window<'_>>,
    snapshot: Option<u64>,
) -> NativeResult<Parsed> {
    let stale = || NativeError::new("stale_snapshot", "会话分段已变化，请刷新后继续阅读");
    let last = segments.last().ok_or_else(stale)?;
    let journal = matches!(ctx.window, ConversationWindow::Journal(_));
    let mut offset = window.as_ref().filter(|_| !journal).map(|w| w.offset);
    if let Some(anchor) = window.and_then(|w| w.anchor) {
        let index = parse_segments(ctx, segments, id, None, snapshot)?;
        let position = index
            .events
            .iter()
            .position(|e| e.id == anchor)
            .ok_or_else(|| NativeError::new("not_found", "此调用在当前会话中不存在或来源已更新"))?;
        offset = Some(position / PAGE * PAGE);
    }
    let mut builder = Builder::new("codex", id, offset);
    match &ctx.window {
        ConversationWindow::Journal(range) => {
            builder.journal = Some(JournalRead {
                range: range.clone(),
                recent: Default::default(),
            })
        }
        ConversationWindow::MemoryTail if snapshot.is_some() => {
            builder.page_size = PAGE * (crate::sessions::task_memory::MAX_PAGES - 1);
        }
        _ => {}
    }
    let mut records = Records::default();
    let mut fingerprint = Sha256::new();
    let mut bytes = 0;
    let mut blocks = 0_u64;
    let mut seen = HashSet::new();
    let mut cumulative = None::<Usage>;
    for (index, part) in segments.iter().enumerate() {
        ctx.check()?;
        if stamp(&part.path) != Some(part.stamp) {
            return Err(stale());
        }
        let (mut file, metadata) = open_transcript(ctx.home, &part.path)?;
        let size = if index + 1 == segments.len()
            && let Some(limit) = snapshot
        {
            limit
                .checked_sub(bytes)
                .filter(|n| *n <= metadata.len())
                .ok_or_else(stale)?
        } else {
            metadata.len()
        };
        bytes += size;
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            blocks = blocks.saturating_add(metadata.blocks());
        }
        fingerprint.update(size.to_le_bytes());
        // Stable response and call IDs are handled by Builder. Identical
        // replayed rows with only a line number must not create new messages.
        let mut current = HashSet::new();
        records.read(
            &part.path,
            &mut file,
            size,
            &mut fingerprint,
            &mut builder,
            |line, row| {
                if matches!(row["type"].as_str(), Some("turn_context" | "session_meta")) {
                    return false;
                }
                let digest: [u8; 32] = Sha256::digest(line).into();
                if seen.contains(&digest) {
                    return true;
                }
                current.insert(digest);
                false
            },
        )?;
        seen.extend(current);
        if builder.native_id.as_deref() != Some(id) || stamp(&part.path) != Some(part.stamp) {
            return Err(stale());
        }
        if let Some(usage) = &builder.total_usage
            && (cumulative.is_none()
                || usage.total_tokens >= cumulative.as_ref().and_then(|u| u.total_tokens))
        {
            cumulative = Some(usage.clone());
        }
    }
    // Thread counters already include prior segments. If the counter has
    // restarted, the sum of distinct response records is the stronger lower bound.
    let mut requests = Usage::default();
    for event in builder.events.iter().filter(|e| e.kind == "model") {
        if let Some(usage) = &event.usage {
            requests.add(usage);
        }
    }
    builder.total_usage = cumulative.filter(|u| u.total_tokens >= requests.total_tokens);
    let mut parsed = builder.finish(
        &last.path,
        bytes,
        Some(blocks.saturating_mul(512)),
        records.warnings,
        offset.is_some(),
        None,
    )?;
    parsed.fingerprint = format!("{:x}", fingerprint.finalize());
    parsed.snapshot_bytes = bytes;
    if journal {
        parsed.events.retain(|event| event.text.is_some());
        parsed.total = parsed.events.len();
        parsed.end = parsed.total;
    }
    ctx.check()?;
    Ok(parsed)
}
