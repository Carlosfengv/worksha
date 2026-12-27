//! A versioned local projection. IPC-only omissions are explicitly restored.
//! Never persist tool arguments, tool output or activity input previews here.
use super::super::{
    journal::{OutputImage, SessionDelivery},
    live::NativeActivity,
    skills::SkillIndex,
    *,
};
use crate::projects::writes::FileWrite;
use flate2::{Compression, read::ZlibDecoder, write::ZlibEncoder};
use serde::{Deserializer, de::Error};
use std::io::{Read, Write};

const MAX_DECODED: u64 = 64 * 1024 * 1024;
fn known<E: Error>(value: &str) -> Result<&'static str, E> {
    // IPC uses closed vocabularies. Never intern arbitrary strings from disk.
    [
        "imported",
        "running",
        "ended",
        "native_cumulative",
        "native_requests",
        "unknown",
        "partial",
        "native_transcript_file",
        "native_database_payload",
        "unreported",
        "native_record",
        "conflicting_evidence",
        "unrecognized_client",
        "sdk_client",
        "ambiguous_evidence",
        "desktop_tool_execution",
        "local",
        "project",
        "native",
        "builtin",
        "configuration",
        "normalized",
        "stdio",
        "remote",
        "thinking",
        "processing",
        "waiting_input",
        "cancelled",
        "error",
        "tool_requested",
        "tool_returned",
        "waiting_approval",
        "reply_recorded",
        "writing",
        "streaming",
    ]
    .into_iter()
    .find(|k| *k == value)
    .ok_or_else(|| E::custom("unknown index label"))
}
pub(in crate::sessions) fn label<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<&'static str, D::Error> {
    known(&String::deserialize(d)?)
}
pub(in crate::sessions) fn optional_label<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Option<&'static str>, D::Error> {
    Option::<String>::deserialize(d)?
        .as_deref()
        .map(known)
        .transpose()
}
#[derive(Serialize, Deserialize)]
struct PrivateCall {
    index: usize,
    skill: Option<Box<SkillEvidence>>,
    product: Option<String>,
    result_at: Option<DateTime<Utc>>,
}
#[derive(Serialize, Deserialize)]
struct Snapshot {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    segments: Vec<jsonl::Segment>,
    #[serde(default)]
    memory_origin: Option<super::super::task_memory::MemoryOrigin>,
    title_stamp: Option<FileStamp>,
    summary: SessionSummary,
    calls: Vec<CallSummary>,
    private_calls: Vec<PrivateCall>,
    skill_index: SkillIndex,
    images: Vec<OutputImage>,
    deliveries: Vec<SessionDelivery>,
    activity: Vec<NativeActivity>,
    context: ContextUsage,
    native_products: Vec<String>,
    unknown: bool,
    writes: Vec<FileWrite>,
    deliverable_writes: Vec<FileWrite>,
    previous_paths: Vec<(usize, String)>,
}

pub(super) fn pack(f: &IndexedFile) -> Option<Vec<u8>> {
    let mut activity = f.activity_messages.to_vec();
    for a in &mut activity {
        a.user_input = None;
    }
    let mut calls = (*f.calls).clone();
    let mut skill_index = (*f.skill_index).clone();
    let private_calls = calls
        .iter_mut()
        .chain(&mut skill_index.injections)
        .enumerate()
        .filter_map(|(index, c)| {
            if let Some(failure) = &mut c.failure {
                failure.message = None;
            }
            (c.skill.is_some() || c.native_agent_product_id.is_some() || c.result_at.is_some())
                .then(|| PrivateCall {
                    index,
                    skill: c.skill.take(),
                    product: c.native_agent_product_id.take(),
                    result_at: c.result_at,
                })
        })
        .collect();
    let previous_paths = f
        .writes
        .iter()
        .chain(&f.deliverable_writes)
        .flat_map(|w| &w.files)
        .enumerate()
        .filter_map(|(i, f)| Some((i, f.previous_path.clone()?)))
        .collect();
    let snapshot = Snapshot {
        segments: f.segments.to_vec(),
        memory_origin: Some(f.summary.memory_origin),
        title_stamp: f.title_stamp,
        summary: f.summary.clone(),
        calls,
        private_calls,
        skill_index,
        images: f.output_images.clone(),
        deliveries: f.deliveries.clone(),
        activity,
        context: f.context.clone(),
        native_products: f.native_products.clone(),
        unknown: f.native_unknown_non_calls,
        writes: f.writes.clone(),
        deliverable_writes: f.deliverable_writes.clone(),
        previous_paths,
    };
    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::fast());
    // A single updated conversation may have many thousands of tiny JSON
    // fields. Feed the deflater in blocks while the cache is being published.
    {
        let mut writer = std::io::BufWriter::with_capacity(32 * 1024, &mut encoder);
        serde_json::to_writer(&mut writer, &snapshot).ok()?;
        writer.flush().ok()?;
    }
    if encoder.total_in() > MAX_DECODED {
        return None;
    }
    encoder.finish().ok()
}

pub(super) fn unpack(
    payload: &[u8],
    agent: &str,
    path: &Path,
    stamp: FileStamp,
    subagents: jsonl::SubagentFiles,
    revision: Option<&str>,
) -> Option<IndexedFile> {
    let mut data = Vec::new();
    ZlibDecoder::new(payload)
        .take(MAX_DECODED + 1)
        .read_to_end(&mut data)
        .ok()?;
    if data.len() as u64 > MAX_DECODED {
        return None;
    }
    let mut v: Snapshot = serde_json::from_slice(&data).ok()?;
    // Re-index old Codex snapshots once. Missing provenance must not promote a worker to a user.
    v.summary.memory_origin = if agent == "codex" {
        v.memory_origin?
    } else {
        v.memory_origin.unwrap_or_default()
    };
    if v.summary.agent_id != agent
        || v.summary.source_path != path.to_string_lossy()
        || v.summary.external_source_id.is_some()
        || v.summary.partial
        || v.calls
            .iter()
            .any(|c| c.agent_id != agent || c.session_id != v.summary.id)
    {
        return None;
    }
    let len = v.calls.len();
    for extra in v.private_calls {
        let call = if extra.index < len {
            v.calls.get_mut(extra.index)?
        } else {
            v.skill_index.injections.get_mut(extra.index - len)?
        };
        call.native_agent_product_id = extra.product;
        call.skill = extra.skill;
        call.result_at = extra.result_at;
    }
    let mut paths = v.previous_paths.into_iter().peekable();
    for (i, file) in v
        .writes
        .iter_mut()
        .chain(&mut v.deliverable_writes)
        .flat_map(|w| &mut w.files)
        .enumerate()
    {
        if paths.peek().is_some_and(|(n, _)| *n == i) {
            file.previous_path = Some(paths.next()?.1);
        }
    }
    Some(IndexedFile {
        agent: agent.to_owned(),
        path: path.into(),
        stamp,
        title_stamp: v.title_stamp,
        subagents,
        database_revision: revision.map(str::to_owned),
        segments: v.segments.into(),
        model_usage: None,
        fact_calls: domain_facts::CallIndex::new(&v.calls),
        calls: v.calls.into(),
        summary: v.summary,
        skill_index: v.skill_index.into(),
        output_images: v.images,
        deliveries: v.deliveries,
        activity_messages: v.activity.into(),
        context: v.context,
        native_products: v.native_products,
        native_unknown_non_calls: v.unknown,
        writes: v.writes,
        deliverable_writes: v.deliverable_writes,
    })
}
