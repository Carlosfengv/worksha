use super::*;

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub(in crate::sessions) struct Segment {
    pub path: PathBuf,
    pub stamp: FileStamp,
    created: Option<String>,
    updated: Option<String>,
}

/// Only the logical session is published. Reuse it while all constituent
/// files are unchanged; deletion or replacement invalidates the entire group.
pub(super) fn retain_unchanged(
    ctx: &SourceContext<'_>,
    paths: &[PathBuf],
    files: &mut HashMap<PathBuf, IndexedFile>,
) -> HashSet<PathBuf> {
    let mut retained = HashSet::new();
    files.retain(|_, file| {
        if file.segments.is_empty() {
            return true;
        }
        if file.title_stamp != stamp(&ctx.home.join(".codex/session_index.jsonl"))
            || file.segments.iter().any(|part| {
                let Ok(i) = paths.binary_search(&part.path) else {
                    return true;
                };
                paths[i].as_os_str() != part.path.as_os_str()
                    || stamp(&paths[i]) != Some(part.stamp)
                    || parser::open_transcript(ctx.home, &paths[i]).is_err()
            })
        {
            return false;
        }
        retained.extend(file.segments.iter().map(|s| s.path.clone()));
        true
    });
    retained
}

pub(super) fn merge(
    ctx: &SourceContext<'_>,
    files: &mut HashMap<PathBuf, IndexedFile>,
) -> NativeResult<usize> {
    let mut groups = HashMap::<String, Vec<PathBuf>>::new();
    for (path, file) in files.iter() {
        groups
            .entry(file.summary.id.clone())
            .or_default()
            .push(path.clone());
    }
    let mut failures = 0;
    for paths in groups.into_values().filter(|paths| paths.len() > 1) {
        ctx.check()?;
        let first = &files[&paths[0]].summary;
        // Never move records across conflicting project identities.
        if paths.iter().any(|p| {
            let other = &files[p].summary;
            first.project_id != other.project_id
                || (first.project_id.is_none() && first.project_path != other.project_path)
        }) {
            continue;
        }
        let mut parts = Vec::new();
        for path in &paths {
            let file = &files[path];
            if file.segments.is_empty() {
                parts.push(Segment {
                    path: path.clone(),
                    stamp: file.stamp,
                    created: file.summary.created_at.clone(),
                    updated: file.summary.updated_at.clone(),
                });
            } else {
                parts.extend_from_slice(&file.segments);
            }
        }
        parts.sort_by(|a, b| {
            (&a.created, &a.updated, &a.path).cmp(&(&b.created, &b.updated, &b.path))
        });
        let last = parts.last().unwrap();
        let id = &first.native_id;
        let mut parsed = match parser::parse_segments(ctx, &parts, id, None, None) {
            Ok(parsed) => parsed,
            Err(_) => {
                ctx.check()?;
                failures += 1;
                continue;
            }
        };
        if let Some(named) = paths
            .iter()
            .map(|p| &files[p])
            .find(|f| f.summary.title_source == "native_title")
        {
            parsed.summary.title.clone_from(&named.summary.title);
            parsed.summary.title_source = "native_title".into();
            for call in &mut parsed.calls {
                call.session_title.clone_from(&named.summary.title);
            }
        }
        let mut merged = indexed_jsonl(
            "codex",
            &last.path,
            last.stamp,
            files[&paths[0]].title_stamp,
            SubagentFiles::default(),
            parsed,
        );
        merged.segments = parts.into();
        for path in paths {
            files.remove(&path);
        }
        files.insert(merged.path.clone(), merged);
    }
    Ok(failures)
}
