//! Keep short, related passages together without asking the model to invent
//! connections. A link describes co-occurrence, never a new memory or decision.
use super::*;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum Kind {
    Guide,
    Branches,
    Variants,
}

pub(super) struct Selection {
    pub kind: Kind,
    pub numbers: Vec<usize>,
    pub nearby: Vec<usize>,
}

// A comparison can name two hosts without knowing the primitive that connects
// them. Take the opening definition and usage paragraphs, never the examples.
pub(super) fn guide(content: &str, terms: &HashSet<String>) -> Option<Selection> {
    let mut lines = content.lines().enumerate();
    if lines.next()?.1.trim() != "---" {
        return None;
    }
    let mut matches = false;
    for (n, text) in lines.by_ref() {
        if n > 24 {
            return None;
        }
        if text.trim() == "---" {
            break;
        }
        if let Some(related) = text.strip_prefix("related:") {
            matches = related
                .trim_matches([' ', '[', ']'])
                .split(',')
                .map(|s| s.trim_matches([' ', '\'', '"']).to_ascii_lowercase())
                .filter(|s| s.len() >= 3 && terms.contains(s))
                .collect::<HashSet<_>>()
                .len()
                >= 2;
        }
    }
    if !matches
        || !lines
            .find(|(_, s)| !s.trim().is_empty())?
            .1
            .starts_with("# ")
    {
        return None;
    }
    let mut numbers = Vec::new();
    let mut hits = HashSet::new();
    for (i, raw) in lines.take(10) {
        let text = raw.trim();
        if text.is_empty() {
            continue;
        }
        if text.starts_with(['#', '|', '>', '!'])
            || text.starts_with("```")
            || text.starts_with("~~~")
        {
            break;
        }
        let words = retrieval::terms(text);
        hits.extend(terms.intersection(&words).filter(|s| s.is_ascii()).cloned());
        numbers.push(i + 1);
        if numbers.len() == 3 {
            break;
        }
    }
    (numbers.len() >= 2 && hits.len() >= 2).then_some(Selection {
        kind: Kind::Guide,
        numbers,
        nearby: vec![],
    })
}

fn identifier(name: &str) -> bool {
    name.len() <= 48
        && name.starts_with(|c: char| c.is_ascii_alphabetic())
        && name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
}

// Only label the opening prose of a component guide. Match its metadata,
// filename and heading; never attribute examples or a later section to it.
pub(super) fn component<'a>(path: &str, content: &'a str) -> Option<(&'a str, Vec<usize>)> {
    let stem = Path::new(path).file_stem()?.to_str()?;
    let mut lines = content.lines().enumerate().take(36);
    if lines.next()?.1.trim() != "---" {
        return None;
    }
    let mut name = None;
    let mut component = false;
    for (_, raw) in lines.by_ref() {
        let s = raw.trim();
        if s == "---" {
            break;
        }
        if let Some(value) = s.strip_prefix("name:")
            && name.replace(value.trim()).is_some()
        {
            return None;
        }
        if s == "kind: component" {
            component = true;
        }
    }
    let title = lines
        .find(|(_, s)| !s.trim().is_empty())?
        .1
        .strip_prefix("# ")?
        .trim();
    if !component || name? != stem || !identifier(title) || normalize(title) != normalize(stem) {
        return None;
    }
    let mut rows = Vec::new();
    for (i, s) in lines {
        if s.trim().is_empty() {
            continue;
        }
        if s.starts_with("    ")
            || s.trim().starts_with(['#', '|', '>', '!', '<', '-', '*'])
            || s.trim().starts_with("```")
            || s.trim().starts_with("~~~")
        {
            break;
        }
        rows.push(i + 1);
        if rows.len() == 3 {
            break;
        }
    }
    (!rows.is_empty()).then_some((title, rows))
}

// Keep contrasting list layouts and the empty-data rule together. Require
// sibling rules in one ordered list. A title, example, or pair of unrelated
// mentions cannot establish a relationship between documents.
pub(super) fn item(s: &str) -> Option<(usize, &str)> {
    let (index, body) = s.split_once(". ")?;
    Some((index.parse().ok()?, body.trim()))
}

pub(super) fn variants(content: &str) -> Option<Selection> {
    let mut found = None;
    let mut fence = None;
    let mut lines = content.lines().enumerate();
    while let Some((i, raw)) = lines.next() {
        if let Some(marker) = ["```", "~~~"]
            .into_iter()
            .find(|p| raw.trim_start().starts_with(p))
        {
            if fence.is_none() {
                fence = Some(marker);
            } else if fence == Some(marker) {
                fence = None;
            }
            continue;
        }
        if fence.is_some() || raw.starts_with(char::is_whitespace) {
            continue;
        }
        let Some((n, simple)) = item(raw) else {
            continue;
        };
        if !simple.starts_with("纯列表") && !simple.starts_with("只有列表时") {
            continue;
        }
        let mut next = lines.clone();
        let mut sibling = |offset: usize| {
            let (j, raw) = next.find(|(_, l)| !l.trim().is_empty())?;
            let (index, body) = item(raw)?;
            (index == n.checked_add(offset)? && j - i <= 5).then_some((j, body))
        };
        let (Some((j, split)), Some((k, empty))) = (sibling(1), sibling(2)) else {
            continue;
        };
        if ![
            "列表带独立",
            "列表有独立",
            "列表含独立",
            "列表与独立",
            "列表包含独立",
        ]
        .iter()
        .any(|prefix| split.starts_with(prefix))
            || !["字段", "详情"].iter().any(|s| split.contains(s))
            || !["空列表", "列表为空"].iter().any(|s| empty.contains(s))
            || !empty.contains("字段")
            || [simple, split, empty]
                .iter()
                .any(|s| s.contains(['?', '？']) || s.contains("]("))
        {
            continue;
        }
        if found.is_some() {
            return None;
        }
        found = Some(Selection {
            kind: Kind::Variants,
            numbers: vec![i + 1, j + 1, k + 1],
            nearby: vec![],
        });
    }
    found
}

fn consumer(line: &str, name: &str) -> Option<String> {
    let (prefix, _) = line.split_once(&format!("={{{name}}}"))?;
    let tag = prefix.rsplit_once('<')?.1;
    if tag.contains('>') {
        return None;
    }
    let component = tag.split_whitespace().next()?;
    let attribute = tag.split_whitespace().next_back()?;
    (identifier(component)
        && component.starts_with(|c: char| c.is_ascii_uppercase())
        && identifier(attribute)
        && component != attribute)
        .then(|| format!("{component}.{attribute}"))
}

fn declaration(line: &str) -> Option<&str> {
    let (name, value) = line.trim().strip_prefix("const ")?.split_once(" = ")?;
    (identifier(name) && value.contains(" ? ") && value.contains(" : ") && value.ends_with(';'))
        .then_some(name)
}

// Deliberately narrow JSX pattern. Require a local derived value and two
// different consumers on opposite sides of one flat conditional. Never join
// same-named variables from unrelated functions or infer runtime behavior.
pub(super) fn branches(content: &str, terms: &HashSet<String>) -> Option<Selection> {
    let lines: Vec<_> = content.lines().collect();
    let mut found: Option<Selection> = None;
    for (start, raw) in lines.iter().enumerate() {
        let Some(header) = raw
            .strip_prefix("function ")
            .or_else(|| raw.strip_prefix("export function "))
        else {
            continue;
        };
        let Some((component, _)) = header.split_once('(') else {
            continue;
        };
        if !identifier(component) {
            continue;
        }
        let body = &lines[start..];
        let Some(end) = body.iter().take(180).position(|s| s.trim_end() == "}") else {
            continue;
        };
        let body = &body[..end];
        let Some(ret) = body.iter().position(|s| s.trim() == "return (") else {
            continue;
        };
        if body[1..]
            .iter()
            .any(|s| s.trim_start().starts_with("function "))
        {
            continue;
        }
        // File and function scope alone are too broad. A container's state
        // hook, parameters or imports can also appear in unrelated topics.
        // Require a named component in the returned markup.
        let mentions_component = body[ret..].iter().any(|row| {
            row.split('<').skip(1).any(|tail| {
                let Some(tag) = tail.split(|c: char| !c.is_ascii_alphanumeric()).next() else {
                    return false;
                };
                if !tag.starts_with(|c: char| c.is_ascii_uppercase()) {
                    return false;
                }
                let lower = tag.to_ascii_lowercase();
                terms.iter().any(|s| {
                    s.is_ascii()
                        && s.len() >= 4
                        && !matches!(
                            s.as_str(),
                            "item" | "page" | "view" | "demo" | "mock" | "test"
                        )
                        && lower.contains(s)
                })
            })
        });
        if !mentions_component {
            continue;
        }
        for (idx, row) in body[..ret].iter().enumerate() {
            let Some(name) = declaration(row) else {
                continue;
            };
            for (i, opener) in body.iter().enumerate().skip(ret) {
                let t = opener.trim();
                if !t.starts_with('{') || !t.ends_with(" ? (") {
                    continue;
                }
                let rest = &body[i + 1..body.len().min(i + 26)];
                let Some(mid) = rest.iter().position(|s| s.trim() == ") : (") else {
                    continue;
                };
                let Some(stop) = rest.iter().position(|s| s.trim() == ")}") else {
                    continue;
                };
                if mid >= stop
                    || rest[..stop]
                        .iter()
                        .any(|s| s.contains(" ? (") || s.contains("=>") || s.contains("const "))
                {
                    continue;
                }
                let uses = |range: std::ops::Range<usize>| {
                    let mut matches = range
                        .filter_map(|n| consumer(rest[n], name).map(|v| (start + i + n + 2, v)));
                    let hit = matches.next()?;
                    matches.next().is_none().then_some(hit)
                };
                let (Some((left, a)), Some((right, b))) = (uses(0..mid), uses(mid + 1..stop))
                else {
                    continue;
                };
                if a == b {
                    continue;
                }
                if let Some(other) = &mut found {
                    // Two properties can be passed to the exact same pair of
                    // components. Keep the first declaration in source order
                    // and rank the others nearby. Separate branches are ambiguous.
                    if other.numbers[1..4] != [start + i + 1, left, right] {
                        return None;
                    }
                    other.nearby.push(start + idx + 1);
                    continue;
                }
                let mut numbers = vec![start + idx + 1, start + i + 1, left, right];
                let mut nearby = Vec::new();
                // Keep the origin of a condition visible. A flag called
                // "open" can belong to the shell, the panel, or the menu.
                for (k, line) in body[..ret].iter().enumerate() {
                    if let Some((vars, _)) = line
                        .trim()
                        .strip_prefix("const ")
                        .and_then(|v| v.split_once(" = "))
                        && vars.split(|c: char| !c.is_ascii_alphanumeric()).any(|v| {
                            v.len() >= 3
                                && t.split(|c: char| !c.is_ascii_alphanumeric())
                                    .any(|word| word == v)
                        })
                        && numbers.len() == 4
                        && k != idx
                    {
                        numbers.push(start + k + 1);
                    }
                }
                // An explicit placement on the named JSX element is more
                // informative than an example using the same component
                // elsewhere. Never guess between competing placements.
                let mut placements = body[ret..].iter().enumerate().filter(|(_, s)| {
                    let Some(jsx) = s.trim_start().strip_prefix('<') else {
                        return false;
                    };
                    let tag = jsx
                        .split_whitespace()
                        .next()
                        .unwrap_or_default()
                        .to_ascii_lowercase();
                    terms
                        .iter()
                        .any(|term| term.len() >= 4 && term.is_ascii() && tag.starts_with(term))
                        && ["side=\"", "placement=\"", "position=\""]
                            .iter()
                            .any(|p| s.contains(p))
                });
                if let Some((k, _)) = placements.next()
                    && placements.next().is_none()
                {
                    numbers.push(start + ret + k + 1);
                }
                let tag = format!("<{component}");
                let mut calls = lines.iter().enumerate().filter(|(_, s)| s.trim() == tag);
                if let Some((n, _)) = calls.next()
                    && calls.next().is_none()
                {
                    let end = lines.len().min(n + 7);
                    nearby.extend((n.saturating_sub(2)..end).map(|j| j + 1));
                    // A simple flag passed by the only caller can identify
                    // which entity owns the state. Stop at the end of the tag.
                    if let Some((_, value)) = row.split_once(" = ")
                        && let Some((flag, _)) = value.split_once(" ? ")
                        && identifier(flag)
                    {
                        let prefix = format!("{flag}={{");
                        if let Some(j) = (n + 1..end)
                            .take_while(|&j| !lines[j].contains('>'))
                            .find(|&j| lines[j].trim_start().starts_with(&prefix))
                        {
                            numbers.push(j + 1);
                        }
                    }
                }
                found = Some(Selection {
                    kind: Kind::Branches,
                    numbers,
                    nearby,
                });
            }
        }
    }
    found
}

// Source numbers here refer to the *returned*, fingerprint-checked citations,
// not the prompt. Only positions are stored, including for supplemental rows.
#[derive(Clone, Serialize, Deserialize, PartialEq)]
pub(super) struct Group {
    kind: Kind,
    pub(super) sources: Vec<usize>,
    cited: usize,
}

pub(super) fn selected(evidence: &[Excerpt]) -> Option<(Kind, Vec<usize>)> {
    let first = evidence.iter().find(|e| e.link.is_some())?;
    let (kind, total) = first.link?;
    let ids: Vec<_> = evidence
        .iter()
        .enumerate()
        .filter_map(|(i, e)| {
            (e.source.path == first.source.path && e.link == first.link).then_some(i + 1)
        })
        .collect();
    (ids.len() == total).then_some((kind, ids))
}

pub(super) fn attach(evidence: &[Excerpt], sources: &mut Vec<Reference>) -> Option<Group> {
    let (kind, ids) = selected(evidence)?;
    let cited = sources.len();
    let mut rows = sources.clone();
    let mut positions = vec![];
    let mut overlap = false;
    for n in ids {
        let row = &evidence[n - 1].source;
        if let Some(i) = rows.iter().position(|s| s == row) {
            overlap = true;
            positions.push(i + 1);
        } else {
            rows.push(row.clone());
            positions.push(rows.len());
        }
    }
    if !overlap || rows.len() > 12 {
        return None;
    }
    *sources = rows;
    Some(Group {
        kind,
        sources: positions,
        cited,
    })
}

// Explain only a flat boolean gate. Parentheses, calls, repeated names and
// mixed operators must retain the exact source without an interpretation.
fn gate(test: &str, sidebar: bool) -> Option<[String; 2]> {
    let and = test.contains(" && ");
    let parts = test.split(if and { " && " } else { " || " });
    let mut seen = HashSet::new();
    let mut sides = [Vec::new(), Vec::new()];
    for part in parts {
        let name = part.strip_prefix('!').unwrap_or(part);
        if !identifier(name) || !seen.insert(name) || seen.len() > 4 {
            return None;
        }
        for (i, side) in sides.iter_mut().enumerate() {
            let positive = (i == 0) != part.starts_with('!');
            let hint = match (sidebar, name, positive) {
                (true, "open", true) => "（侧栏展开）",
                (true, "open", false) => "（侧栏折叠）",
                (true, "isMobile", true) => "（移动端）",
                (true, "isMobile", false) => "（非移动端）",
                _ => "",
            };
            side.push(format!(
                "{name} 为{}{hint}",
                if positive { "真" } else { "假" }
            ));
        }
    }
    Some([
        sides[0].join(if and { " 且 " } else { " 或 " }),
        sides[1].join(if and { " 或 " } else { " 且 " }),
    ])
}

fn values(line: &str) -> Option<(&str, &str, &str)> {
    let (_, body) = line.strip_suffix(';')?.split_once(" = ")?;
    let (flag, branches) = body.split_once(" ? ")?;
    let (yes, no) = branches.split_once(" : ")?;
    let simple = |s: &str| {
        (!s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())) || s.split('.').all(identifier)
    };
    (identifier(flag) && simple(yes) && simple(no)).then_some((flag, yes, no))
}

// Only label the two flags from a verified useSidebar declaration.
// Enumerate both operands, including the short-circuiting value.
fn sidebar_cases(condition: &str) -> Option<Vec<(String, bool)>> {
    let and = condition.contains(" && ");
    let (first, second) = condition.split_once(if and { " && " } else { " || " })?;
    let (device, state) = if first.ends_with("isMobile") {
        (first, second)
    } else {
        (second, first)
    };
    if !matches!(device, "isMobile" | "!isMobile") || !matches!(state, "open" | "!open") {
        return None;
    }
    let mut rows = vec![];
    for (mobile, platform) in [(true, "移动端"), (false, "桌面端（非移动端）")] {
        for (open, action) in [(false, "折叠"), (true, "展开")] {
            let a = mobile != device.starts_with('!');
            let b = open != state.starts_with('!');
            let truth = if and { a && b } else { a || b };
            rows.push((
                format!("{platform} · 侧栏{action}（isMobile={mobile}, open={open}）"),
                truth,
            ));
        }
    }
    Some(rows)
}

#[test]
fn conditions_require_a_simple_gate_and_a_known_owner_for_sidebar_words() {
    let [yes, no] = gate("!isMobile && !open", true).unwrap();
    assert_eq!(yes, "isMobile 为假（非移动端） 且 open 为假（侧栏折叠）");
    assert_eq!(no, "isMobile 为真（移动端） 或 open 为真（侧栏展开）");
    assert_eq!(
        gate("!open || busy", false).unwrap()[1],
        "open 为真 且 busy 为假"
    );
    for test in ["a || b && c", "busy()", "a && !a", "!!ready", "(a && b)"] {
        assert!(gate(test, true).is_none());
    }
    assert!(values("const total = ready ? 0 : promo ? 1 : 2;").is_none());
}

impl Group {
    pub(super) fn calculation(&self) -> Option<confidence::Reason> {
        match self.kind {
            Kind::Branches => Some(confidence::Reason::ProjectSidebar),
            Kind::Variants => Some(confidence::Reason::ProjectLayout),
            Kind::Guide => None,
        }
    }

    pub(super) fn formula(&self, lines: &[Value]) -> Option<Formula> {
        let row = |i: usize| lines.get(self.sources.get(i)?.checked_sub(1)?);
        let first = row(0)?;
        let path = first["path"].as_str()?;
        let kind = if self.is_variants() { "guide" } else { "code" };
        for i in 0..self.sources.len() {
            if row(i)?["path"] != path || row(i)?["kind"] != kind {
                return None;
            }
        }
        let text = |i| row(i)?["text"].as_str();
        if self.is_variants() {
            let (n, simple) = item(text(0)?)?;
            let (next, split) = item(text(1)?)?;
            let (last, empty) = item(text(2)?)?;
            if self.sources.len() != 3 || n.checked_add(1)? != next || n.checked_add(2)? != last {
                return None;
            }
            return layout_width(simple, split, empty).map(Formula::Layout);
        }
        if self.kind != Kind::Branches
            || !matches!(
                values(text(0)?)?,
                (
                    "read" | "isRead",
                    "0",
                    "alerts.length" | "notifications.length"
                )
            )
        {
            return None;
        }
        // Reuse the same verified useSidebar binding and truth table as the
        // reader. Cases are computed here from current lines, never the LLM.
        let mut rows = lines.to_vec();
        let view = self.view(&mut rows)?;
        let cases = view["cases"].as_array()?;
        if cases.len() != 6 {
            return None;
        }
        let recipient = |i: usize| {
            let pair = cases[i]["result"].as_str()?.split_once(" 使用 ")?.0;
            let (name, prop) = pair.split_once('.')?;
            (name.len() <= 48 && identifier(name) && matches!(prop, "value" | "count"))
                .then(|| pair.to_owned())
        };
        Some(Formula::Sidebar([
            recipient(0)?,
            recipient(1)?,
            recipient(2)?,
            recipient(3)?,
        ]))
    }

    pub(super) fn is_variants(&self) -> bool {
        self.kind == Kind::Variants
    }

    // No model-supplied text or indices survive a malformed answer. The
    // independently selected rows remain available for manual inspection.
    pub(super) fn local(evidence: &[Excerpt], sources: &mut Vec<Reference>) -> Option<Self> {
        let (kind, ids) = selected(evidence)?;
        *sources = ids
            .iter()
            .map(|id| evidence[*id - 1].source.clone())
            .collect();
        Some(Self {
            kind,
            sources: (1..=ids.len()).collect(),
            cited: 0,
        })
    }

    pub(super) fn view(&self, lines: &mut [Value]) -> Option<Value> {
        let text = |n: usize| lines.get(self.sources.get(n)?.checked_sub(1)?)?["text"].as_str();
        let mut cases = Vec::new();
        let summary = match self.kind {
            Kind::Guide => text(0)?.to_owned(),
            Kind::Variants => {
                if self.sources.len() != 3 {
                    return None;
                }
                for (i, when) in ["纯列表", "列表带独立字段", "列表为空"]
                    .into_iter()
                    .enumerate()
                {
                    let (_, rule) = item(text(i)?)?;
                    cases.push(json!({"when":when,"result":rule,"sources":[self.sources[i]]}));
                }
                "列表的布局条件与数据状态".to_owned()
            }
            Kind::Branches => {
                let name = declaration(text(0)?)?;
                let a = consumer(text(2)?, name)?;
                let b = consumer(text(3)?, name)?;
                let condition = text(1)?.strip_prefix('{')?.strip_suffix(" ? (")?;
                let sidebar = (4..self.sources.len()).find(|&i| {
                    text(i).is_some_and(|s| {
                        s.strip_prefix("const { ")
                            .and_then(|s| s.strip_suffix(" } = useSidebar();"))
                            .is_some_and(|vars| {
                                let names: Vec<_> = vars.split(", ").collect();
                                names.contains(&"open") && names.contains(&"isMobile")
                            })
                    })
                });
                if let Some([yes, no]) = gate(condition, sidebar.is_some()) {
                    let mut refs = self.sources[1..4].to_vec();
                    if let Some(i) = sidebar {
                        refs.push(self.sources[i]);
                    }
                    let situations = sidebar
                        .and_then(|_| sidebar_cases(condition))
                        .unwrap_or_else(|| vec![(yes, true), (no, false)]);
                    for (when, truth) in situations {
                        let target = if truth { &a } else { &b };
                        cases.push(json!({"when":when,"result":format!("{target} 使用 {name}"),"sources":refs}));
                    }
                }
                if let Some((flag, yes, no)) = values(text(0)?) {
                    for (positive, value) in [(true, yes), (false, no)] {
                        let when = match (flag, positive) {
                            ("read" | "isRead", true) => format!("已读（{flag} 为真）"),
                            ("read" | "isRead", false) => format!("未读（{flag} 为假）"),
                            (_, true) => format!("{flag} 为真"),
                            (_, false) => format!("{flag} 为假"),
                        };
                        cases.push(json!({"when":when,"result":format!("{name} = {value}"),"sources":[self.sources[0]]}));
                    }
                }
                format!(
                    "当 {condition} 成立时，{a} 引用 {name}，否则由 {b} 引用。{}",
                    text(0)?
                )
            }
        };
        let mut view = json!({"kind":self.kind,"text":summary,"sources":self.sources});
        // Attribute a usage paragraph only when the opening definition
        // names the same identifier as the file. Don't borrow a caller's
        // name or assume the first option in a comparison is the subject.
        if self.kind == Kind::Guide
            && let Some(name) = text(0)?.trim_start_matches('`').split(['`', ' ']).next()
            && identifier(name)
            && let Some(stem) = Path::new(lines[self.sources[0] - 1]["path"].as_str()?)
                .file_stem()
                .and_then(|s| s.to_str())
            && normalize(name) == normalize(stem)
        {
            view["subject"] = json!(name);
        }
        if !cases.is_empty() {
            view["cases"] = Value::Array(cases);
        }
        let start = if self.kind == Kind::Guide { 1 } else { 4 };
        if self.sources.len() > start {
            view["usage"] = json!(
                (start..self.sources.len())
                    .map(text)
                    .collect::<Option<Vec<_>>>()?
            );
        }
        for &id in &self.sources {
            if id > self.cited {
                lines.get_mut(id.checked_sub(1)?)?["supplemental"] = json!(true);
            }
        }
        Some(view)
    }
}

#[test]
fn layout_rules_are_bound_to_one_current_guide_in_source_order() {
    let guide = |text: &str| json!({"path":"docs/view.md","kind":"guide","text":text});
    let mut lines = vec![
        guide("4. 列表行或 Empty。空列表仍可有独立字段。加载失败不能当作空数据。"),
        guide("2. 纯列表 --scroll body 列表占满正文宽度。工具栏和列值无需单独建栏。"),
        guide(
            "3. --scroll columns。xl 起左栏 18rem，右侧列表占满余宽，两栏独立滚动。窄屏先列表再详情，共用 PageBody 滚动。保留数字 0。字段属于当前页签。禁止直接复用基本信息。",
        ),
    ];
    let group = Group {
        kind: Kind::Variants,
        sources: vec![2, 3, 1],
        cited: 1,
    };
    assert!(matches!(group.formula(&lines), Some(Formula::Layout(18))));
    lines[0]["path"] = json!("docs/another.md");
    assert!(group.formula(&lines).is_none());
    lines[0] = guide("4. 列表行或 Empty。空列表仍可有独立字段。");
    assert!(group.formula(&lines).is_none());
}

fn layout_width(simple: &str, split: &str, empty: &str) -> Option<u16> {
    for (line, required) in [
        (
            simple,
            &[
                "纯列表",
                "--scroll body",
                "列表占满正文宽度",
                "工具栏和列值无需单独建栏",
            ][..],
        ),
        (
            split,
            &[
                "--scroll columns",
                "两栏独立滚动",
                "窄屏先列表再详情，共用 PageBody 滚动",
                "禁止直接复用基本信息",
                "保留数字 0",
                "属于当前页签",
            ][..],
        ),
        (
            empty,
            &["或 Empty", "空列表仍可有独立字段", "加载失败不能当作空数据"][..],
        ),
    ] {
        if !required.iter().all(|s| line.contains(s))
            || [
                "不保留",
                "禁止保留",
                "不要",
                "不得",
                "不再",
                "改为",
                "除非",
                "例外",
                "无需保留",
                "不能保留",
                "禁止使用",
                "禁止分栏",
            ]
            .iter()
            .any(|s| line.contains(s))
        {
            return None;
        }
    }
    let width = split
        .split_once("xl 起左栏 ")?
        .1
        .split_once("rem，右侧列表占满余宽")?
        .0;
    width.parse().ok().filter(|v| *v > 0)
}
