//! Project knowledge is a local projection. Never persist repository text in the model index.
use super::*;
use std::{
    fs,
    io::Read,
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::Path,
};

const GUIDE_LIMIT: usize = 256;
const BYTE_LIMIT: u64 = 128 * 1024;
mod bounded;
pub(super) use bounded::with_read_status;

#[derive(Serialize)]
struct Guide {
    path: String,
    title: String,
    lines: Vec<Value>,
}

pub(super) fn read_file(root: &Path, name: &str) -> Option<String> {
    bounded::read(root, name)
}

fn matches_project(root: &Path, project: &str) -> bool {
    root.parent().is_some()
        && root.to_str().is_some_and(|path| {
            local_agent_core::projects::identity(path)
                .is_some_and(|id| id.id == project && id.git_root.as_deref() == Some(path))
        })
}

pub(super) fn project_head(root: &Path, project: &str) -> Option<String> {
    let project = project.to_owned();
    bounded::probe(root, move |dir| {
        if !matches_project(dir, &project) {
            return None;
        }
        read_checked(dir, ".git/HEAD")
    })
}

fn read_checked(root: &Path, name: &str) -> Option<String> {
    if !Path::new(name)
        .components()
        .all(|part| matches!(part, std::path::Component::Normal(_)))
    {
        return None;
    }
    let path = root.join(name);
    if path.canonicalize().ok()? != path {
        return None;
    }
    let mut opts = fs::OpenOptions::new();
    opts.read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    #[cfg(target_os = "macos")]
    opts.custom_flags(libc::O_NOFOLLOW_ANY | libc::O_NONBLOCK);
    let file = opts.open(&path).ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() || meta.nlink() != 1 || meta.len() > BYTE_LIMIT {
        return None;
    }
    let mut text = String::new();
    file.take(BYTE_LIMIT + 1).read_to_string(&mut text).ok()?;
    if text.len() as u64 > BYTE_LIMIT || text.contains('\0') {
        return None;
    }
    Some(text)
}

fn read_doc(root: &Path, name: &str) -> Option<Guide> {
    let text = read_file(root, name)?;
    let mut header = text.starts_with("---");
    let mut fence = false;
    let mut title = None;
    let mut lines = vec![];
    for (i, raw) in text.lines().enumerate() {
        let s = raw.trim();
        if header {
            if i > 0 && s == "---" {
                header = false;
            }
            continue;
        }
        if s.starts_with("```") || s.starts_with("~~~") {
            fence = !fence;
            continue;
        }
        if fence {
            continue;
        }
        if let Some(h) = s.strip_prefix("# ") {
            title.get_or_insert_with(|| clean(h, 70).0);
            continue;
        }
        let s = s.strip_prefix("- ").unwrap_or(s);
        if s.starts_with(['#', '<', '|', '!', '[']) || s.chars().count() < 8 {
            continue;
        }
        let (s, truncated) = clean(s, 360);
        if truncated || s.contains("[已隐藏") || s.contains("[Worksha") {
            continue;
        }
        lines.push(json!({"line":i+1,"text":s}));
        if lines.len() == 8 {
            break;
        }
    }
    if lines.is_empty() {
        return None;
    }
    Some(Guide {
        path: name.into(),
        title: title.unwrap_or_else(|| name.into()),
        lines,
    })
}

fn guide_names(root: &Path) -> Result<(Vec<String>, bool)> {
    let mut names = vec![
        "AGENTS.md".to_owned(),
        "CLAUDE.md".into(),
        "CONTRIBUTING.md".into(),
        "docs/maintaining.md".into(),
        "component-documentation-guidelines.md".into(),
    ];
    let mut partial = false;
    for folder in [
        "docs/agent-guides",
        "docs/agent-guides/components",
        "docs/agent-guides/blocks",
        "docs/decisions",
        "docs/adr",
    ] {
        let dir = root.join(folder);
        if dir.canonicalize().ok().as_ref() != Some(&dir) {
            continue;
        }
        let entries = fs::read_dir(&dir).map_err(|_| unavailable())?;
        for (index, e) in entries.enumerate() {
            if index >= 1024 {
                partial = true;
                break;
            }
            let name = e.map_err(|_| unavailable())?.file_name();
            let Some(name) = name.to_str() else { continue };
            if name.len() <= 128
                && name.ends_with(".md")
                && !name.starts_with('.')
                && name
                    .chars()
                    .all(|c| c.is_alphanumeric() || "._-".contains(c))
            {
                names.push(format!("{folder}/{name}"));
            }
        }
    }
    names.sort();
    Ok((names, partial))
}

fn guides(root: &Path, project: &str) -> Result<(Vec<Guide>, bool)> {
    let project = project.to_owned();
    let Some(names) = bounded::probe(root, move |dir| {
        Some(if matches_project(dir, &project) {
            guide_names(dir)
        } else {
            Err(changed())
        })
    }) else {
        return Ok((vec![], true));
    };
    let (names, mut partial) = names?;
    let mut result = Vec::new();
    for name in names {
        if result.len() == GUIDE_LIMIT {
            partial = true;
            break;
        }
        if let Some(g) = read_doc(root, &name) {
            result.push(g);
        } else if bounded::stalled(root) {
            partial = true;
            break;
        }
    }
    Ok((result, partial))
}

fn rank(query: &HashSet<String>, text: &str) -> usize {
    retrieval::terms(text)
        .intersection(query)
        .filter(|word| !retrieval::generic(word))
        .count()
}

// Common words such as "文档" or "页面" occur across unrelated guides. A
// matching module name or a pair of distinctive title terms is required.
fn module_match(query: &str, terms: &HashSet<String>, doc: &Guide) -> bool {
    let compact = |s: &str| {
        s.chars()
            .filter(|c| c.is_alphanumeric())
            .flat_map(char::to_lowercase)
            .collect::<String>()
    };
    let name = compact(
        Path::new(&doc.path)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or_default(),
    );
    (name.chars().count() >= 4 && compact(query).contains(&name)) || rank(terms, &doc.title) >= 2
}

pub(super) fn read(
    ctx: &Context<'_>,
    project: &str,
    read_guides: bool,
    version: Option<decisions::Version>,
) -> ApiResult {
    let visible = |s: &&Source| s.project_id == project && !s.temporary;
    let sources: Vec<_> = ctx.sources.values().filter(visible).collect();
    if sources.is_empty() {
        return Err(changed());
    }
    let mut receipts = Vec::new();
    if let Some(rule) = automatic::load(ctx.state, project)? {
        for r in rule.receipts.iter().rev() {
            let Some(s) = ctx
                .sources
                .get(&r.session)
                .filter(visible)
                .filter(|s| s.identity == r.identity)
            else {
                continue;
            };
            if let Ok(t) = ctx.checked(&r.task, r.revision)
                && t.project_id == project
            {
                receipts.push(
                    json!({"at":r.at,"source":s,"title":r.reason.and_then(confidence::Reason::derived).unwrap_or(&t.title),"reason":r.reason,
                    "id":t.id,"revision":t.revision,"unrelated":r.unrelated}),
                );
            }
        }
    }
    let (mut docs, partial) = if read_guides {
        let path = sources
            .iter()
            .find_map(|s| s.root.as_deref())
            .ok_or_else(changed)?;
        let root = Path::new(path);
        guides(root, project)?
    } else {
        (vec![], false)
    };
    let day = maintenance::today();
    let mut checked = Vec::new();
    let mut selected = Vec::new();
    let mut progress = Value::Null;
    if let Some(v) = version {
        let t = ctx.checked(&v.id, v.revision)?;
        if t.project_id != project || t.auto_use.paused || highlights::group(&t, day) != "progress"
        {
            return Err(changed());
        }
        let mut entries = t
            .entries
            .iter()
            .rev()
            .filter(|e| {
                e.author == "用户" && !t.expired(e, day) && !intent::plan_instruction(&e.text)
            })
            .take(6)
            .collect::<Vec<_>>();
        if entries.is_empty() {
            return Err(changed());
        }
        entries.reverse();
        let trace =
            ctx.check_evidence(&t, Some(&entries.iter().map(|e| e.key.as_str()).collect()))?;
        let query = format!(
            "{} {}",
            t.title,
            entries
                .iter()
                .map(|e| e.text.as_str())
                .collect::<Vec<_>>()
                .join(" ")
        );
        let q = retrieval::terms(&query);
        let mut candidates = Vec::new();
        for other in store::tasks(ctx.state)? {
            if other.project_id != project
                || other.auto_use.paused
                || !ctx.visible(&other)
                || !other.eligible(true, true)
                || highlights::group(&other, day) != "agreement"
            {
                continue;
            }
            for e in other
                .entries
                .iter()
                .filter(|e| e.agreement() && !other.expired(e, day))
            {
                let score = rank(&q, &format!("{} {}", other.title, e.text));
                if score >= 2 {
                    candidates.push((score, other.clone(), e.text.clone()));
                    break;
                }
            }
        }
        candidates.sort_by_key(|v| std::cmp::Reverse(v.0));
        let mut verified = ctx.page_verifier();
        for (_, task, text) in candidates.into_iter().take(5) {
            if verified(&task) {
                selected.push(
                    json!({"id":task.id,"revision":task.revision,"title":task.title,"text":text}),
                );
                checked.push(task);
                if selected.len() == 3 {
                    break;
                }
            }
        }
        let mut relevant = Vec::new();
        for doc in docs {
            if !module_match(&query, &q, &doc) {
                continue;
            }
            let mut matches = doc
                .lines
                .iter()
                .map(|line| (rank(&q, line["text"].as_str().unwrap_or_default()), line))
                .collect::<Vec<_>>();
            matches.sort_by_key(|v| std::cmp::Reverse(v.0));
            let score = matches[0].0 + rank(&q, &doc.title);
            if matches[0].0 > 0 {
                relevant.push((
                    score,
                    Guide {
                        lines: vec![matches[0].1.clone()],
                        ..doc
                    },
                ));
            }
        }
        relevant.sort_by_key(|v| std::cmp::Reverse(v.0));
        docs = relevant.into_iter().take(3).map(|v| v.1).collect();
        let reports = t
            .entries
            .iter()
            .filter(|e| {
                t.topic.is_some()
                    && e.kind == Kind::Report
                    && !t.expired(e, day)
                    && entries.iter().any(|user| user.session_id == e.session_id)
            })
            .collect::<Vec<_>>();
        progress = json!({"title":t.title,"partial":t.partial||trace.partial,"entries":entries,"activity":trace.activity,"reports":reports});
        checked.push(t);
    }
    ctx.publish(||{
        if day!=maintenance::today(){return Err(changed());}
        for t in &checked{
            if ctx.checked(&t.id,t.revision)?.auto_use.paused{return Err(changed());}
        }
        if let Some(task)=checked.last().filter(|_|!progress.is_null()){
            progress["projectFacts"]=json!(history::project_facts(ctx,task));
        }
        receipts.retain(|r|ctx.checked(r["id"].as_str().unwrap_or_default(),r["revision"].as_u64().unwrap_or_default() as u32).is_ok());
        json_value(json!({"scope":ctx.scope,"data":{"sessions":sources.len(),"receipts":receipts,"guides":docs,"partial":partial,"progress":progress,"knowledge":selected}}))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn guides_use_real_line_numbers_and_skip_links_code_and_metadata() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let guide = root.join("AGENTS.md");
        fs::write(&guide,"---\ntitle: private metadata\n---\n# 详情页资源布局\n```\nnot a rule\n```\n- 详情页应使用 Dialog 编辑。\n").unwrap();
        std::os::unix::fs::symlink(&guide, root.join("CLAUDE.md")).unwrap();
        fs::create_dir(root.join(".git")).unwrap();
        let project = local_agent_core::projects::identity(root.to_str().unwrap())
            .unwrap()
            .id;
        assert!(guides(&root, "other").is_err());
        let (docs, partial) = guides(&root, &project).unwrap();
        assert!(!partial);
        assert_eq!(docs.len(), 1);
        assert_eq!(
            docs[0].lines,
            vec![json!({"line":8,"text":"详情页应使用 Dialog 编辑。"})]
        );
        assert!(!module_match(
            "review 这份文档",
            &retrieval::terms("review 这份文档"),
            &docs[0]
        ));
        fs::hard_link(&guide, root.join("other")).unwrap();
        assert!(guides(&root, &project).unwrap().0.is_empty());
    }
}
