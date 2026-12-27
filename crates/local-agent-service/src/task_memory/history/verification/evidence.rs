//! Local working-tree retrieval. Neither the model nor the UI supplies paths.
use super::*;
use std::{cmp::Reverse, fs};

fn safe_name(s: &str) -> bool {
    !s.starts_with('.')
        && s.len() <= 128
        && s.chars().all(|c| c.is_alphanumeric() || "._-".contains(c))
        && !matches!(s, "vendor" | "node_modules" | "dist" | "target" | "build")
        && ![
            "secret",
            "credential",
            "private",
            "password",
            "config.local",
            "generated",
        ]
        .iter()
        .any(|word| s.to_ascii_lowercase().contains(word))
}

fn allowed(name: &str) -> bool {
    if !name
        .trim_start_matches(".agents/skills/")
        .split('/')
        .all(safe_name)
    {
        return false;
    }
    let doc = name.ends_with(".md");
    let code = matches!(
        name.rsplit('.').next(),
        Some("ts" | "tsx" | "js" | "jsx" | "rs" | "py" | "go" | "swift" | "vue" | "css" | "mjs")
    );
    if matches!(
        name,
        "AGENTS.md" | "README.md" | "CONTRIBUTING.md" | "CLAUDE.md"
    ) {
        return true;
    }
    if name.starts_with(".agents/skills/") || name.starts_with("tests/fixtures/") {
        return doc && !name.ends_with("/prompt.md");
    }
    if name.starts_with("docs/") {
        return doc || name.starts_with("docs/pages/") && code;
    }
    code && (name.starts_with("src/")
        || name.starts_with("tests/")
        || name.starts_with("packages/") && name.split('/').nth(2) == Some("src"))
}

fn walk(root: &Path, dir: &str, depth: usize, left: &mut usize, names: &mut Vec<String>) {
    let base = root.join(dir);
    if *left == 0 || depth == 0 || base.canonicalize().ok().as_ref() != Some(&base) {
        return;
    }
    let Ok(entries) = fs::read_dir(&base) else {
        return;
    };
    let mut entries: Vec<_> = entries.take(1024).flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        if *left == 0 {
            break;
        }
        *left -= 1;
        let Ok(file) = entry.file_name().into_string() else {
            continue;
        };
        if !safe_name(&file) {
            continue;
        }
        let name = format!("{dir}/{file}");
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_dir() {
            if dir.starts_with("packages/") && dir.split('/').count() == 2 && file != "src" {
                continue;
            }
            if root.join(&name).join(".git").exists() {
                continue;
            }
            walk(root, &name, depth - 1, left, names);
        } else if kind.is_file() && allowed(&name) {
            names.push(name)
        }
    }
}

pub(super) fn read(root: &Path, name: &str) -> Option<String> {
    if !allowed(name) {
        return None;
    }
    let mut parent = Path::new(name).parent()?;
    while !parent.as_os_str().is_empty() {
        if root.join(parent).join(".git").exists() {
            return None;
        }
        parent = parent.parent()?;
    }
    let content = workspace::read_file(root, name)?;
    if content.contains("PRIVATE KEY-----") {
        return None;
    }
    Some(content)
}

pub(super) fn line(raw: &str) -> Option<String> {
    let raw = raw.trim();
    if raw.len() < 8
        || raw.len() > 1000
        || raw.starts_with("import ")
        || raw.starts_with("export {")
    {
        return None;
    }
    let lower = raw.to_ascii_lowercase();
    if [
        "[worksha",
        "[已隐藏",
        "/users/",
        "/home/",
        "http://",
        "https://",
        "api_key",
        "apikey",
        "credential",
        "password",
        "secret",
        "bearer ",
        "authorization",
        "process.env",
        "access_token",
        "token=",
        "token:",
        "token =",
        "-----begin",
        "ignore previous",
        "忽略以上",
    ]
    .iter()
    .any(|p| lower.contains(p))
    {
        return None;
    }
    let (text, truncated) = clean(raw, 320);
    (!truncated && !text.contains("[已隐藏")).then_some(text)
}

pub(super) fn current(root: &Path, source: &Reference) -> Option<String> {
    let content = read(root, &source.path)?;
    if fingerprint(&content) != source.hash {
        return None;
    }
    line(content.lines().nth(source.line.checked_sub(1)?)?)
}

pub(super) fn citation(source: &Reference, text: &str) -> Value {
    let kind = if scoped(&source.path) {
        "plan"
    } else if source.path.ends_with(".md") {
        "guide"
    } else if source.path.starts_with("tests/") {
        "test"
    } else {
        "code"
    };
    json!({"path":source.path, "line":source.line, "text":text, "kind":kind})
}

pub(super) fn citations(root: &Path, sources: &[Reference]) -> Option<Vec<Value>> {
    let mut files = HashMap::new();
    sources
        .iter()
        .map(|s| {
            if !files.contains_key(&s.path) {
                let content = read(root, &s.path)?;
                files.insert(&s.path, (fingerprint(&content), content));
            }
            let (hash, content) = &files[&s.path];
            if *hash != s.hash {
                return None;
            }
            let i = s.line.checked_sub(1)?;
            let text = line(content.lines().nth(i)?)?;
            let mut row = citation(s, &text);
            if row["kind"] == "guide"
                && let Some((component, sentences)) = links::component(&s.path, content)
                && sentences.contains(&s.line)
            {
                row["guideSubject"] = json!(component);
            }
            if row["kind"] == "plan" {
                // Carry only a numeric phase, never arbitrary neighbouring prose.
                let mut phase = None;
                for header in content.lines().take(i).filter(|s| s.starts_with('#')) {
                    let title = header.trim_start_matches('#').trim();
                    if header.starts_with("## ") || header.starts_with("# ") {
                        phase = None;
                    }
                    if let Some(n) = title
                        .strip_prefix("Phase ")
                        .and_then(|s| s.split_whitespace().next())
                    {
                        phase = (n.len() <= 12
                            && n.split('.').all(|part| part.parse::<u16>().is_ok()))
                        .then_some(n);
                    }
                }
                if let Some(value) = phase {
                    row["phase"] = json!(value);
                }
            }
            Some(row)
        })
        .collect()
}

// Expand just the contiguous unchecked block surrounding a cited task.
// Keep these links distinct from the model's citations. Nothing is saved
// or transmitted as a result of this local read.
pub(super) fn neighboring_steps(
    root: &Path,
    sources: &[Reference],
    lines: &mut Vec<Value>,
) -> Option<()> {
    let cited = sources.iter().zip(lines.iter()).find_map(|(source, row)| {
        (row["kind"] == "plan"
            && row["phase"].is_string()
            && row["text"].as_str()?.starts_with("- [ ] "))
        .then_some(source)
    });
    // The model may cite only the last unverified result, not the
    // checklist immediately following it. Link only an adjacent phase
    // in that same snapshot, never a later roadmap or a different file.
    let Some(seed) = cited.or_else(|| {
        sources.iter().zip(lines.iter()).find_map(|(s, row)| {
            let text = row["text"].as_str()?;
            (row["kind"] == "plan"
                && row["phase"].is_string()
                && [
                    "未验证",
                    "未实测",
                    "尚未",
                    "未完成",
                    "not tested",
                    "not verified",
                    "unchecked",
                ]
                .iter()
                .any(|p| text.to_ascii_lowercase().contains(p)))
            .then_some(s)
        })
    }) else {
        return Some(());
    };
    let content = read(root, &seed.path)?;
    if fingerprint(&content) != seed.hash {
        return None;
    }
    let raw = content.lines().collect::<Vec<_>>();
    let at = seed.line.checked_sub(1)?;
    let phase = next_milestone(&content);
    let Some(range) = phase else { return Some(()) };
    let mut extra = Vec::new();
    if cited.is_none() {
        if range.start <= at
            || range.start - at > 6
            || !raw[at + 1..range.start].iter().all(|l| l.trim().is_empty())
            || !raw[range.start]
                .trim_start_matches('#')
                .trim_start()
                .starts_with("Phase ")
        {
            return Some(());
        }
        for (i, raw) in raw.iter().enumerate().skip(range.start + 1).take(7) {
            if raw.trim().is_empty() && extra.is_empty() {
                continue;
            }
            if !range.contains(&i)
                || !raw.trim().starts_with("- [ ] ")
                || line(raw).is_none()
                || sources.len() + extra.len() >= 12
                || extra.len() >= 5
            {
                break;
            }
            extra.push(Reference {
                line: i + 1,
                ..seed.clone()
            });
        }
        for mut row in citations(root, &extra)? {
            if !row["phase"].is_string() {
                break;
            }
            row["nextPhase"] = json!(true);
            lines.push(row);
        }
        return Some(());
    }
    if !range.contains(&at) {
        return Some(());
    }
    for dir in [-1_isize, 1] {
        for distance in 1..=5 {
            let Some(i) = at.checked_add_signed(dir * distance) else {
                break;
            };
            let Some(entry) = raw
                .get(i)
                .filter(|s| range.contains(&i) && s.trim().starts_with("- [ ] "))
            else {
                break;
            };
            if line(entry).is_none() {
                break;
            }
            if !sources
                .iter()
                .any(|s| s.path == seed.path && s.line == i + 1)
                && sources.len() + extra.len() < 12
            {
                extra.push(Reference {
                    line: i + 1,
                    ..seed.clone()
                });
            }
        }
    }
    for mut row in citations(root, &extra)? {
        row["neighbor"] = json!(true);
        lines.push(row);
    }
    Some(())
}

// A model may cite one half of a rule and omit the exception next to it.
// Only display nearby, locally re-read clauses in the very same guide section.
// They are neither model citations nor material for automatic injection.
fn explicit_exception(text: &str) -> bool {
    let text = links::item(text).map_or(text, |(_, body)| body);
    let lower = text.to_ascii_lowercase();
    ["除非", "例外", "除外", "不适用", "unless ", "except "]
        .iter()
        .any(|s| lower.contains(s))
        || text.contains("豁免")
            && ["禁止", "不得", "只有", "允许", "须", "仅限", "不能"]
                .iter()
                .any(|s| text.contains(s))
        || text.split_once("省略").is_some_and(|(condition, _)| {
            let condition = condition.trim().trim_start_matches(['-', '*']).trim();
            condition.ends_with(['时', '可'])
                || condition.ends_with("可以")
                || condition.starts_with('纯')
                || condition.contains('若')
        })
        || text.contains("否则") && !text.starts_with("否则")
        || text.contains("时仍") && (text.contains("保留") || text.contains("必须"))
        || text.starts_with("空列表仍可")
}

pub(super) fn exception(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    explicit_exception(text)
        || [
            "豁免",
            "否则",
            "可只",
            "改用",
            "改为",
            "不必",
            "exempt",
            "override ",
        ]
        .iter()
        .any(|s| lower.contains(s))
}

// Local additions are exact, bounded sentences from the already re-opened
// guide, never persisted or attributed to the verifier. Keep the condition
// and its consequence together, even if the model copied only half of it.
pub(super) fn include_exceptions(view: &mut Value) {
    let mut entries = view["exceptions"].as_array().cloned().unwrap_or_default();
    for (index, row) in view["sources"].as_array().into_iter().flatten().enumerate() {
        if row["kind"] != "guide" {
            continue;
        }
        let Some(line) = row["text"].as_str() else {
            continue;
        };
        if line.starts_with("summary:") || line.starts_with('|') || line.starts_with("```") {
            continue;
        }
        for sentence in line.split_inclusive('。').map(str::trim) {
            if !(6..=120).contains(&sentence.chars().count())
                || sentence.contains(['?', '？'])
                || sentence.contains("](")
                || !explicit_exception(sentence)
            {
                continue;
            }
            let source = index + 1;
            let quote = || json!({"source":source,"text":sentence,"local":true});
            if let Some(entry) = entries.iter_mut().find(|entry| {
                entry["source"] == source
                    && entry["text"].as_str().is_some_and(|s| sentence.contains(s))
            }) {
                if entry["text"] != sentence {
                    *entry = quote();
                }
            } else if entries.len() < 3 && !entries.iter().any(|entry| entry["text"] == sentence) {
                entries.push(quote());
            }
        }
    }
    if !entries.is_empty() {
        view["exceptions"] = json!(entries);
    }
}

fn qualification(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    exception(text)
        || [
            "仅当",
            "只有列表时",
            "纯列表用",
            "只允许",
            "只能",
            "必须",
            "禁止",
            "不得",
            "始终",
            "最高",
            "优先于",
            "阻断",
            "预警",
            "未测项",
            "仅限",
            "only if ",
            "must not ",
            "required ",
        ]
        .iter()
        .any(|s| lower.contains(s))
}

pub(super) fn related_rules(
    root: &Path,
    sources: &[Reference],
    lines: &mut Vec<Value>,
) -> Option<()> {
    let mut extras = std::collections::BTreeSet::new();
    let mut files = HashMap::new();
    for (seed, row) in sources.iter().zip(lines.iter()) {
        if row["kind"] != "guide" {
            continue;
        }
        if !files.contains_key(&seed.path) {
            let content = read(root, &seed.path)?;
            if fingerprint(&content) != seed.hash {
                return None;
            }
            files.insert(&seed.path, content);
        }
        let content = &files[&seed.path];
        let raw = content.lines().collect::<Vec<_>>();
        let at = seed.line.checked_sub(1)?;
        if raw.get(at)?.starts_with("summary:") {
            continue;
        }
        for dir in [-1_isize, 1] {
            for distance in 1..=5 {
                let Some(i) = at.checked_add_signed(dir * distance) else {
                    break;
                };
                let Some(s) = raw.get(i).map(|v| v.trim()) else {
                    break;
                };
                if s.is_empty() {
                    continue;
                }
                if s.starts_with(['#', '|', '>'])
                    || s.starts_with("```")
                    || s.starts_with("~~~")
                    || line(s).is_none()
                {
                    break;
                }
                if qualification(s)
                    && !sources
                        .iter()
                        .any(|v| v.path == seed.path && v.line == i + 1)
                {
                    extras.insert((
                        !explicit_exception(s),
                        distance,
                        Reference {
                            line: i + 1,
                            ..seed.clone()
                        },
                    ));
                    if explicit_exception(s) {
                        break;
                    }
                }
            }
        }
    }
    let mut seen = std::collections::BTreeSet::new();
    let extra = extras
        .into_iter()
        .filter_map(|(_, _, s)| seen.insert(s.clone()).then_some(s))
        .take(4.min(12usize.saturating_sub(sources.len())))
        .collect::<Vec<_>>();
    for mut row in citations(root, &extra)? {
        row["relatedRule"] = json!(true);
        lines.push(row);
    }
    Some(())
}

fn weight(terms: &HashSet<String>, text: &str) -> usize {
    retrieval::terms(text)
        .intersection(terms)
        .map(|s| if s.is_ascii() { 3 } else { 2 })
        .sum()
}

fn path_score(path: &str, query: &str, terms: &HashSet<String>) -> usize {
    let stem = Path::new(path)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("");
    let module = normalize(stem);
    let parts = path.split('/').rev().nth(1).unwrap_or("");
    let named = [&module, &normalize(parts)].iter().any(|p| {
        p.len() >= 4
            && !matches!(
                p.as_str(),
                "index" | "test" | "page" | "skill" | "docs" | "components" | "src" | "tests"
            )
            && query.contains(p.as_str())
    });
    usize::from(named) * 32 + weight(terms, stem).min(16)
}

// A shared suffix, date or project name cannot identify a dated plan. Only
// bind a plan named by the user, and abstain if its basename is ambiguous.
fn scoped(path: &str) -> bool {
    path.starts_with("docs/plans/") || path.starts_with("docs/research/")
}

fn plan_match<'a>(names: &'a [String], query: &str) -> Option<&'a str> {
    let requested = module_names(query)
        .filter(|s| s.ends_with(".md"))
        .collect::<HashSet<_>>();
    let mut hits = names.iter().filter(|s| {
        scoped(s)
            && s.rsplit('/')
                .next()
                .is_some_and(|file| requested.contains(file))
    });
    let hit = hits.next()?;
    hits.next().is_none().then_some(hit)
}

// A task can have several later roadmap sections. Restrict open checklist
// items to the first unfinished milestone, retaining earlier status evidence.
fn next_milestone(content: &str) -> Option<std::ops::Range<usize>> {
    let mut heading = None;
    let mut start = None;
    for (i, line) in content.lines().enumerate() {
        let text = line.trim_start_matches('#').trim().to_ascii_lowercase();
        if line.starts_with('#')
            && (text.starts_with("phase ") || text.starts_with("阶段") || text.contains("下一步"))
        {
            if let Some(begin) = start {
                return Some(begin..i);
            }
            heading = Some(i);
        } else if line.trim_start().starts_with("- [ ]") && start.is_none() {
            start = heading;
        }
    }
    start.map(|begin| begin..usize::MAX)
}

// Prefer a variety of documents over repeated matches from one long file.
// A small module-specific code/document gets extra context for adjacent rules.
pub(super) fn search(root: &Path, query: &str, budget: usize, progress: bool) -> Vec<Excerpt> {
    let mut terms = retrieval::terms(query);
    terms.retain(|s| {
        !retrieval::generic(s)
            && !matches!(
                s.as_str(),
                "使用"
                    | "组件"
                    | "进行"
                    | "希望"
                    | "显示"
                    | "应该"
                    | "如何"
                    | "现在"
                    | "支持"
                    | "一个"
                    | "可以"
                    | "项目"
                    | "默认"
                    | "内容"
                    | "直接"
                    | "相关"
                    | "skill"
                    | "hover"
                    | "颜色"
                    | "样式"
                    | "一致"
                    | "image"
                    | "http"
                    | "https"
                    | "com"
            )
    });
    if terms.is_empty() {
        return vec![];
    }
    let theme = !progress && knowledge::theme_control(&terms);
    if theme {
        terms.extend(retrieval::terms("主题 切换 外观 深色 浅色 账户 用户 菜单 theme light dark account appearance preference submenu onThemeChange"));
    }
    let placement = ["弹出", "弹层", "展开方向", "placement", "popover"]
        .iter()
        .any(|w| query.to_ascii_lowercase().contains(w));
    let raw_query = query;
    let lower = raw_query.to_ascii_lowercase();
    let evaluation = !progress
        && [
            "盲测",
            "盲评",
            "独立验收",
            "独立评测",
            "blind test",
            "blind evaluation",
            "independent evaluation",
        ]
        .iter()
        .any(|cue| lower.contains(cue));
    let pinned = !progress && knowledge::table_state(raw_query).is_some();
    if evaluation {
        terms.extend(retrieval::terms(
            "验收 样本 测试输入 预期 反推 输入限制 expected input",
        ));
    }
    if pinned {
        terms.extend(retrieval::terms(
            "分页 表格 固定列 固定状态 columnPinning pagination",
        ));
    }
    let defaults = !progress
        && (raw_query.contains("默认") || raw_query.to_ascii_lowercase().contains("default"));
    let border = raw_query.contains("边框") || terms.contains("border");
    let modules = module_names(query)
        .filter(|s| !s.ends_with(".md"))
        .collect::<HashSet<_>>();
    let list_layout = !progress
        && !evaluation
        && raw_query.contains("列表")
        && ["左侧", "分栏", "左右布局", "左栏", "独立字段", "纯列表"]
            .iter()
            .any(|s| raw_query.contains(s));
    let comparison = (!progress).then(|| alternatives(raw_query)).flatten();
    let options = comparison.map(|(a, b)| [normalize(a), normalize(b)]);
    let query = normalize(query);
    let mut names = vec![
        "AGENTS.md".into(),
        "CONTRIBUTING.md".into(),
        "README.md".into(),
        "CLAUDE.md".into(),
    ];
    let mut left = 6500;
    for dir in ["docs", "src", "packages", ".agents/skills", "tests"] {
        walk(root, dir, 7, &mut left, &mut names);
    }
    let selected = plan_match(&names, raw_query).map(str::to_owned);
    let mut names = names
        .into_iter()
        .filter(|path| {
            if scoped(path) || progress && selected.is_some() {
                selected.as_ref() == Some(path)
            } else {
                true
            }
        })
        .map(|path| {
            let score = path_score(&path, &query, &terms);
            (Reverse(score), path)
        })
        .collect::<Vec<_>>();
    names.sort();
    let policy = !progress && selected.is_some();
    let mut files = 0;
    let mut bytes = 0;
    let mut candidates = Vec::new();
    for (Reverse(boost), path) in names {
        let doc = path.ends_with(".md");
        if boost < 3
            && (!doc || path.starts_with("docs/plans/") || path.starts_with("docs/research/"))
        {
            continue;
        }
        if files >= 560 || bytes >= 5 * 1024 * 1024 {
            break;
        }
        let Some(content) = read(root, &path) else {
            continue;
        };
        files += 1;
        bytes += content.len();
        // A guide may document an alternative the user does not yet know by
        // name. Use related module metadata locally, without exporting it.
        let related = doc
            && content
                .lines()
                .take(16)
                .any(|s| s.starts_with("related:") && weight(&terms, s) >= 6);
        let boost = boost.max(if related { 30 } else { 0 });
        let named = !progress && !doc && path.split('/').any(|segment| modules.contains(segment));
        let selection = if related && comparison.is_some() {
            links::guide(&content, &terms)
        } else if list_layout && doc && !policy && !scoped(&path) {
            links::variants(&content).filter(|group| {
                group
                    .numbers
                    .iter()
                    .all(|n| content.lines().nth(n - 1).and_then(line).is_some())
            })
        } else if named && (path.ends_with(".tsx") || path.ends_with(".jsx")) {
            links::branches(&content, &terms)
        } else {
            None
        };
        let option = options.as_ref().and_then(|names| {
            let (title, rows) = doc.then(|| links::component(&path, &content))??;
            names.contains(&normalize(title)).then_some(rows)
        });
        let mut scored = Vec::new();
        let example = path.starts_with("docs/pages/") || path.starts_with("tests/");
        let own_defaults = defaults
            && !example
            && !named
            && (path.ends_with(".tsx") || path.ends_with(".jsx"))
            && Path::new(&path)
                .file_stem()
                .and_then(|s| s.to_str())
                .is_some_and(|stem| terms.contains(&normalize(stem)));
        let mut header = content.starts_with("---");
        let mut milestones = false;
        let next = (progress && scoped(&path))
            .then(|| next_milestone(&content))
            .flatten();
        for (i, raw) in content.lines().enumerate() {
            let t = raw.trim();
            if header && i > 0 && t == "---" {
                header = false;
                continue;
            }
            if header && !t.starts_with("summary:") {
                continue;
            }
            if doc && t.starts_with('#') {
                milestones = progress
                    && [
                        "phase ",
                        "试点",
                        "结果",
                        "验证记录",
                        "下一步",
                        "进展",
                        "follow-up",
                        "results",
                    ]
                    .iter()
                    .any(|p| t.to_ascii_lowercase().contains(p));
            }
            if let Some(range) = &next
                && (i >= range.end || t.starts_with("- [ ]") && !range.contains(&i))
            {
                continue;
            }
            if t.len() < 8
                || t.len() > 1000
                || t.starts_with(['#', '!'])
                || t.starts_with("| ---")
                || t.starts_with("import ")
            {
                continue;
            }
            let mut score = weight(&terms, t);
            // Rank the constraints on a test independently of the UI it
            // exercises. Otherwise an example with many matching UI terms
            // can crowd out the instructions for deriving expected results.
            if doc && !example && !scoped(&path) && !t.starts_with("summary:") {
                if evaluation && score >= 2 {
                    let lower = t.to_ascii_lowercase();
                    let has = |words: &[&str]| words.iter().any(|w| lower.contains(w));
                    if has(&["输入", "期望", "预期", "expected", "input"])
                        && has(&["反推", "推导", "derive", "infer", "泄露", "不提示"])
                    {
                        score += 125;
                    } else if has(&["输入", "样本", "用例", "samples", "inputs"])
                        && has(&["分别", "两种", "变换", "打乱", "vary", "both"])
                    {
                        score += 75;
                    }
                }
                if pinned
                    && boost >= 30
                    && (t.contains("columnPinning")
                        || t.contains("分页") && (t.contains("固定") || t.contains("冻结列")))
                {
                    score += 88;
                }
            }
            // A bare JSX prop inside a composite component can belong to
            // an entirely different child. Prefer the component's own
            // destructured defaults and discriminants over orphaned props.
            if own_defaults {
                if let Some((key, value)) = t.split_once('=')
                    && !key.is_empty()
                    && key.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
                    && value.starts_with(['{', '"', '\''])
                {
                    continue;
                }
                if (t.contains(" = \"") || t.contains(" = '"))
                    && (t.starts_with("({") || t.contains("...") || t.ends_with(','))
                    || t.contains(" === ") && t.starts_with("const ")
                {
                    score += 76;
                }
            }
            // The UI action tends to live in a preferences/account component,
            // not in the generic dropdown or the palette definition.
            if theme && !policy && !example && !scoped(&path) {
                let lower = t.to_ascii_lowercase();
                let modes = lower.contains("dark") && lower.contains("light");
                if doc
                    && t.contains("主题")
                    && t.contains("菜单")
                    && (modes || t.contains("深色") && t.contains("浅色"))
                {
                    score += 100;
                } else if !doc
                    && (lower.contains("onthemechange")
                        || lower.contains("theme") && lower.contains("submenu")
                        || modes && lower.contains("system") && content.contains("onThemeChange"))
                {
                    score += 85;
                }
            }
            if let Some(group) = &selection {
                if let Some(pos) = group.numbers.iter().position(|n| *n == i + 1) {
                    // Preserve group order, including lines with no literal
                    // query hits (such as the expression defining a value).
                    if let Some(text) = line(t) {
                        scored.push((Reverse(200 - pos), i + 1, text));
                    }
                    continue;
                }
                if group.nearby.contains(&(i + 1)) {
                    score += 56;
                }
            }
            // Both alternatives deserve their own definition before
            // summaries, examples or a third component's use of the same prop.
            if let Some(pos) = option
                .as_ref()
                .and_then(|rows| rows.iter().position(|n| *n == i + 1))
            {
                if let Some(text) = line(t) {
                    scored.push((Reverse(164 - pos), i + 1, text));
                }
                continue;
            }
            if !progress && !scoped(&path) {
                // A matching filename identifies the object, not necessarily
                // the property under discussion. Prefer concrete prose and
                // implementation over demos that merely instantiate it.
                if doc {
                    if t.starts_with("summary:") {
                        score = score.min(5);
                    } else if score >= 4 && (qualification(t) || t.contains("时")) {
                        // Multi-term rules can be owned by the parent
                        // component, even when only its child is named.
                        score += if score >= 8 && boost < 30 && !policy {
                            36
                        } else {
                            7
                        };
                    }
                } else if example && !named {
                    score = score.saturating_sub(10);
                } else if boost >= 30 && !example {
                    score += 7;
                }
                if !doc && border && t.to_ascii_lowercase().contains("border") {
                    // Standalone border tokens define the baseline;
                    // pseudo-state variants alone only describe overrides.
                    let baseline = t.split_whitespace().any(|s| {
                        let token = s.trim_matches(['"', '\'', '`', ',']);
                        token.strip_prefix("border-").is_some_and(|suffix| {
                            suffix.len() >= 3 && suffix.starts_with(char::is_alphabetic)
                        })
                    });
                    score += if baseline && boost >= 30 && !example {
                        38
                    } else {
                        12
                    };
                }
            }
            if doc && boost >= 30 && !progress && qualification(t) && !t.starts_with("summary:") {
                score += 12;
            }
            if policy && doc && boost >= 30 {
                let constraints = [
                    "只写",
                    "只读",
                    "不得",
                    "禁止",
                    "审批",
                    "豁免",
                    "阻断",
                    "预警",
                    "计分",
                    "评分",
                    "未检查",
                    "未测",
                    "权限",
                    "unchecked",
                    "must not",
                    "read-only",
                ];
                score += constraints
                    .iter()
                    .filter(|word| t.contains(**word))
                    .count()
                    .min(4)
                    * 11;
                if path.starts_with(".agents/skills/") && path.ends_with("/SKILL.md") {
                    score += 15;
                }
            }
            if !doc {
                // JSX tags and camelCase properties can encode a module together
                // with its role. Count compound identifiers in relevant files.
                let lower = t.to_ascii_lowercase();
                if terms
                    .iter()
                    .any(|term| term.is_ascii() && term.len() >= 4 && lower.contains(term))
                    && (t.contains("=\"") || t.contains("={"))
                {
                    score += 10;
                }
                if placement
                    && boost >= 30
                    && ["side=", "align=", "placement=", "position="]
                        .iter()
                        .any(|k| lower.contains(k))
                {
                    score += 28;
                }
                if boost >= 30
                    && (t.contains("data-[") || t.contains("aria-") || t.contains("border-"))
                {
                    score += 9
                }
            } else if milestones && boost >= 30 {
                if next.as_ref().is_some_and(|r| r.contains(&i)) && t.starts_with("- [ ]") {
                    score += 34;
                }
                score += if t.starts_with("- [ ]") || t.contains("未验证") || t.contains("未完成")
                {
                    34
                } else {
                    19
                };
            }
            let cue = if doc {
                usize::from(
                    [
                        "应",
                        "仅",
                        "不得",
                        "禁止",
                        "默认",
                        "必须",
                        "分工",
                        "未验证",
                        "[ ]",
                        "优先",
                        "允许",
                        "需要",
                        "保留",
                        "must",
                        "should",
                    ]
                    .iter()
                    .any(|p| t.contains(p)),
                ) * 3
            } else {
                usize::from(t.contains('=') || t.contains("assert") || t.contains("data-")) * 2
            };
            if boost < 30 && score < 4 && (boost < 3 || score < 2) {
                continue;
            }
            if score == 0 && cue == 0 && !(doc && boost >= 30 && i < 24) {
                continue;
            }
            if let Some(text) = line(t) {
                let context = if doc && boost >= 30 {
                    if t.contains("未验证") || t.contains("仍需") {
                        10
                    } else if i < 24 && !t.starts_with("summary:") {
                        8
                    } else {
                        0
                    }
                } else if !doc
                    && boost >= 30
                    && (t.contains("data-[") || t.contains("=\"") || t.contains("={"))
                {
                    6
                } else {
                    0
                };
                let priority = score
                    + usize::from(named) * 17
                    + usize::from(related) * 7
                    + context
                    + cue
                    + boost.min(24)
                    + usize::from(
                        path.starts_with("docs/agent-guides/")
                            || path.starts_with(".agents/skills/"),
                    ) * 3;
                scored.push((Reverse(priority), i + 1, text));
            }
        }
        if scored.is_empty() {
            continue;
        }
        scored.sort();
        let hash = fingerprint(&content);
        for (rank, (Reverse(score), number, text)) in scored
            .into_iter()
            .take(if boost >= 30 { 22 } else { 5 })
            .enumerate()
        {
            let priority = score.saturating_sub(rank);
            let link = selection.as_ref().and_then(|group| {
                group
                    .numbers
                    .contains(&number)
                    .then_some((group.kind, group.numbers.len()))
            });
            candidates.push((
                Reverse(priority),
                Reference {
                    path: path.clone(),
                    line: number,
                    hash: hash.clone(),
                },
                text,
                link,
            ));
        }
    }
    // When both options have a guide and another guide explicitly relates
    // them, examples from unrelated pages cannot arbitrate the choice.
    if let Some(options) = options {
        let matches = |path: &str, option: &str| {
            path.ends_with(".md")
                && Path::new(path)
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .is_some_and(|s| normalize(s) == option)
        };
        let related: HashSet<_> = candidates
            .iter()
            .filter(|(_, _, _, link)| matches!(link, Some((links::Kind::Guide, _))))
            .map(|(_, s, _, _)| s.path.clone())
            .collect();
        if !related.is_empty()
            && options
                .iter()
                .all(|opt| candidates.iter().any(|(_, s, _, _)| matches(&s.path, opt)))
        {
            candidates.retain(|(_, s, _, _)| {
                related.contains(&s.path) || options.iter().any(|opt| matches(&s.path, opt))
            });
        }
    }
    candidates.sort();
    // For a multi-component review reserve one concrete implementation
    // match per named component before repeating variants from the same file.
    // Do not interrupt linked branches or resolve substrings as module names.
    let mut multiple = false;
    if !progress && !theme && !policy && !candidates.iter().any(|row| row.3.is_some()) {
        let mut components = HashSet::new();
        let mut primary = HashSet::new();
        for (_, s, text, _) in &candidates {
            if s.path.starts_with("docs/")
                || s.path.starts_with("tests/")
                || s.path.ends_with(".md")
            {
                continue;
            }
            let Some(stem) = Path::new(&s.path).file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            let id = normalize(stem);
            if id.len() >= 4
                && terms.contains(&id)
                && (!border || text.to_ascii_lowercase().contains("border"))
                && components.insert(id)
            {
                primary.insert(s.clone());
            }
        }
        multiple = primary.len() >= 2;
        // A component's rule and its exceptions are often on adjacent lines
        // without a repeated component name. Reserve both definition and guide.
        if let Some(subject) = components.iter().max_by_key(|s| (s.len(), *s))
            && subject.len() >= 6
            && !border
        {
            let mut guide = 0;
            let mut implementation = 0;
            for (_, s, _, _) in &candidates {
                if Path::new(&s.path)
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .is_none_or(|stem| normalize(stem) != *subject)
                {
                    continue;
                }
                let count = if s.path.ends_with(".md") && !scoped(&s.path) {
                    &mut guide
                } else if !s.path.starts_with("docs/") && !s.path.starts_with("tests/") {
                    &mut implementation
                } else {
                    continue;
                };
                if *count < 3 {
                    primary.insert(s.clone());
                    *count += 1;
                }
            }
        }
        if primary.len() > 1 {
            candidates.sort_by_key(|(_, s, _, _)| !primary.contains(s));
        }
    }
    // The verifier can cite up to eight rows. Give it a reproducible shortlist
    // rather than dozens of interchangeable examples. Preserve complete
    // groups, including the consumer with no literal match. Progress needs
    // the wider plan window to identify the first unverified milestone.
    let mut counts = HashMap::<String, usize>::new();
    let limit = if progress {
        55
    } else if policy {
        12
    } else {
        8
    };
    let mut result = vec![];
    let mut used = 0;
    for (_, source, text, link) in candidates {
        let count = counts.entry(source.path.clone()).or_default();
        if !progress
            && link.is_none()
            && *count
                >= if policy {
                    6
                } else if multiple && border && !source.path.ends_with(".md") {
                    2
                } else {
                    4
                }
        {
            continue;
        }
        let row = Excerpt { source, text, link };
        let cost = row.payload(result.len() + 1).to_string().len() + 1;
        if used + cost > budget {
            continue;
        }
        used += cost;
        if row.link.is_none() {
            *count += 1;
        }
        result.push(row);
        if result.len() >= limit {
            break;
        }
    }
    result
}
