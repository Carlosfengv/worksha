//! Stable navigation labels for historical proposals. Only use anchors in a
//! complete, validated user turn. A label is not a decision or a permission.
use super::*;

pub(super) fn request(text: &str) -> Option<&str> {
    let body = text.split_once("## My request:").map_or(text, |(_, s)| s);
    let value = body.split("<image").next()?.trim();
    (value.chars().count() <= 360
        && !value.contains(['@', '\\', '<', '>', '[', ']', '\n'])
        && ![
            "http:", "https:", "/Users/", "/home/", "提交", "推送", "commit ", "部署",
        ]
        .iter()
        .any(|p| value.contains(p))
        && !intent::temporary(value)
        && !intent::plan_instruction(value)
        && !intent::progress(value)
        && validated(value, 360).ok()? == value)
        .then_some(value)
}

// A compact single-valued assignment can be grouped even if the model
// invents a different field name on the next pass. Never strip a condition.
fn assignment(value: &str) -> Option<(&str, &str)> {
    let text = value.trim_end_matches(['.', '。']);
    if [
        "如果", "是否", "可能", "不要", "只有", "除非", "仅在", "临时", "不是", "不再", " when ",
        " if ", " except ", " not ",
    ]
    .iter()
    .any(|s| text.to_lowercase().contains(s))
    {
        return None;
    }
    let (name, value) = [
        "统一使用",
        "使用",
        "改为",
        "改成",
        "更正为",
        "设为",
        "采用",
        "固定为",
        " now uses ",
        " uses ",
        " changed to ",
    ]
    .into_iter()
    .filter_map(|verb| text.split_once(verb))
    .min_by_key(|(name, _)| name.len())?;
    let name = name.trim();
    let value = value.trim();
    if !(3..=32).contains(&name.chars().count())
        || !name
            .chars()
            .all(|c| c.is_alphanumeric() || " _-".contains(c))
        || !(1..=32).contains(&value.len())
        || !value
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
        || !value.bytes().any(|b| b.is_ascii_alphanumeric())
        || ![
            "格式",
            "币种",
            "单位",
            "时区",
            "编码",
            "版本",
            "超时",
            "超时时间",
            "重试次数",
            "策略",
            "算法",
            " format",
            " currency",
            " unit",
            " timezone",
            " encoding",
            " version",
            " timeout",
            " retries",
            " policy",
            " algorithm",
        ]
        .iter()
        .any(|key| name.to_lowercase().ends_with(key))
    {
        return None;
    }
    Some((name, value))
}

// Protect distinct pages within a conversation. A module ID or an explicit
// short page name wins over the category alone.
fn page_name(text: &str) -> Option<&str> {
    let (prefix, _) = text.split_once("详情页")?;
    let name = prefix.strip_prefix("对于").unwrap_or(prefix);
    ((2..=14).contains(&name.chars().count())
        && name.chars().all(char::is_alphanumeric)
        && !["这种", "这个", "某些", "当前", "默认"].contains(&name))
    .then_some(name)
}

// Match an explicit subject and an aspect, never just a shared keyword. Keep
// an explicit page/file identifier so local requirements stay local.
// Intent only. Modes, location, defaults and exceptions must come from
// the current worktree. Styling a dark chart is not a theme picker.
pub(super) fn theme_control(terms: &HashSet<String>) -> bool {
    let any = |words: &[&str]| words.iter().any(|w| terms.contains(*w));
    let pair = any(&["dark", "深色", "暗色", "黑夜"]) && any(&["light", "浅色", "亮色", "白天"]);
    let theme = any(&["主题", "theme", "外观"])
        || pair
        || any(&["dark", "深色", "暗色", "夜间"]) && any(&["mode", "模式"]);
    theme
        && !any(&[
            "邮件", "话题", "subject", "topic", "email", "kafka", "订阅", "图表", "chart", "码块",
            "题色", "色板", "syntax",
        ])
        && (any(&[
            "切换", "入口", "菜单", "按钮", "开关", "toggle", "switch", "picker", "dropdown",
            "menu", "choose", "change",
        ]) || any(&["跟随", "偏好", "system", "preference", "选项"])
            && (pair || any(&["主题", "theme", "外观"])))
}

// A repro may be disposable while the interaction between two features is
// durable. Preserve the question, never the sample rows or sizes as defaults.
pub(super) fn table_state(text: &str) -> Option<&'static str> {
    let lower = text.to_ascii_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| lower.contains(w));
    let words = lower.split(|c: char| !c.is_ascii_alphanumeric());
    let component = if words.clone().any(|s| s == "datatable") {
        "DataTable"
    } else if lower.contains("表格") || words.clone().any(|s| s == "table") {
        "表格"
    } else {
        return None;
    };
    (has(&["分页", "翻页", "每页", "pagination", "page size"])
        && (has(&["固定列", "列固定", "冻结列", "锁定列", "columnpinning"])
            || has(&["pinning", "pinned", "frozen"]) && has(&["column"])))
    .then_some(component)
}

pub(super) fn label(text: &str) -> Option<String> {
    // A taxonomy question is separate from changing any one of its pages.
    // Include the list itself in the key so different catalogues stay apart.
    if text.contains("布局") && text.contains("区分") && text.matches('页').count() >= 3 {
        let (_, list) = text.split_once("区分")?;
        let mut pages = Vec::new();
        for part in list.split(['，', ',', '、']) {
            let part = part.trim().trim_start_matches("基本的");
            let (name, tail) = part.split_once('页')?;
            if !(2..=10).contains(&name.chars().count()) || !name.chars().all(char::is_alphanumeric)
            {
                return None;
            }
            let suffix = if tail.starts_with('面') {
                "页面"
            } else {
                "页"
            };
            pages.push(format!("{name}{suffix}"));
        }
        if (3..=6).contains(&pages.len()) {
            return Some(format!("页面布局 · {}的区别", pages.join("、")));
        }
    }
    if let Some((name, _)) = assignment(text) {
        return Some(name.into());
    }
    let lower = text.to_lowercase();
    let has = |terms: &[&str]| terms.iter().any(|s| lower.contains(s));
    let mut modules = verification::module_names(text);
    let module = modules.next();
    if modules.next().is_some() || has(&["盲测", "盲评", "blind test", "独立验收"]) {
        return None;
    }
    let mut names = Vec::new();
    if let Some(table) = table_state(text) {
        names.push(if table == "DataTable" {
            "DataTable · 固定列与分页"
        } else {
            "表格 · 固定列与分页"
        });
    }
    let switch =
        has(&["租户", "工作区", "空间", "workspace", "tenant"]) && has(&["切换", "switch"]);
    let account = has(&[
        "个人设置",
        "账户信息",
        "用户菜单",
        "user settings",
        "account menu",
    ]);
    if switch
        && has(&[
            "导航", "sidebar", "侧栏", "logo", "avatar", "头像", "收起", "折叠",
        ])
    {
        names.push(if account {
            "侧栏 · 空间切换与账户菜单"
        } else {
            "导航 · 空间切换与标识"
        });
    } else if !switch && theme_control(&retrieval::terms(text)) {
        names.push("主题切换入口");
    } else if account && (switch || has(&["dark", "light", "主题", "语言", "theme"])) {
        names.push("账户菜单 · 切换入口");
    }
    if has(&["详情", "detail"])
        && has(&["列表", "list"])
        && has(&["左侧", "右侧", "分栏", "左右布局", "split"])
    {
        names.push("详情页 · 列表与分栏布局");
    }
    if has(&["编辑", "修改", "edit "])
        && has(&["dialog", "弹窗", "对话框", "drawer", "抽屉"])
        && has(&["入口", "默认", "default"])
    {
        names.push("编辑 · 默认入口");
    }
    if has(&["表格", "table"]) && has(&["边框", "border"]) && has(&["颜色", "统一", "color"])
    {
        names.push("表格 · 边框颜色");
    }
    if has(&["布局", "layout"])
        && has(&["验收", "acceptance"])
        && has(&["骨架", "模板", "skeleton"])
    {
        names.push("页面布局 · 模板与验收");
    }
    // A technical subject at the start is more specific than a generic aspect.
    let subject = text
        .split(|c: char| !c.is_ascii_alphanumeric() && !matches!(c, '_' | '-'))
        .next()?;
    if (2..=36).contains(&subject.len())
        && subject.starts_with(|c: char| c.is_ascii_alphabetic())
        && !retrieval::generic(&subject.to_lowercase())
        && ![
            "the", "use", "when", "if", "please", "for", "we", "set", "all", "this", "only",
            "default",
        ]
        .contains(&subject.to_lowercase().as_str())
    {
        let facets = [
            (
                "选中样式",
                &["选中", "selected", "selection"][..],
                &["背景", "圆角", "radius", "background", "样式"][..],
            ),
            (
                "重试策略",
                &["重试", "retry", "retries"],
                &["最多", "上限", "次数", "退避", "max", "backoff"],
            ),
            (
                "缓存期限",
                &["缓存", "cache"],
                &["过期", "有效期", "ttl", "expiry"],
            ),
            (
                "访问权限",
                &["权限", "access"],
                &["只读", "允许", "禁止", "deny", "read-only"],
            ),
        ];
        let mut matches = facets.into_iter().filter(|(_, a, b)| has(a) && has(b));
        if let Some((aspect, _, _)) = matches.next() {
            if !names.is_empty() || matches.next().is_some() || module.is_some_and(|m| m != subject)
            {
                return None;
            }
            return Some(format!("{subject} · {aspect}"));
        }
    }
    let [name] = names.as_slice() else {
        return None;
    };
    Some(match module.or_else(|| page_name(text)) {
        Some(id) => format!("{id} · {name}"),
        None => (*name).into(),
    })
}

// Only explicit subjects with an independently named property can cross
// conversation boundaries. A generic local label needs its original thread.
pub(super) fn shared(subject: &str, text: &str) -> bool {
    assignment(text).is_some_and(|(name, _)| name == subject)
        || verification::module_names(text).any(|m| subject.starts_with(&format!("{m} · ")))
        || page_name(text).is_some_and(|m| subject.starts_with(&format!("{m} · ")))
}

// Only discard an exploratory request with no durable constraint. Never
// discard an explicit save, mixed decision or targeted verification.
pub(super) fn inspiration(text: &str) -> bool {
    let text = text
        .split_once("## My request:")
        .map_or(text, |(_, s)| s)
        .trim();
    let lower = text.to_ascii_lowercase();
    let has = |tokens: &[&str]| tokens.iter().any(|word| text.contains(word));
    let examples = has(&["灵感", "参考这种"])
        && (text.contains("https://")
            || has(&["调研", "找一些", "找些"]) && text.contains("方案")
            || text.contains("参考这种")
                && text.chars().count() < 30
                && !text.contains(['，', ',', '；', ';']));
    // A diagnostic question about an agent or skill is not itself a
    // project decision. Keep instructions with a concrete constraint.
    let diagnostic = (lower.contains("skill") || lower.contains("agent"))
        && (lower.starts_with("review ") && text.contains("是否具备")
            || text.starts_with("帮我分析")
                && text.trim_end_matches(['。', '？', '?']).ends_with("原因"));
    // "Will this review affect the release?" concerns the current change.
    // The object of that question can itself contain words like "spec" or
    // "acceptance". Keep policy questions, choices and mixed instructions.
    let impact = text.chars().count() <= 160
        && !text.contains(['\n', '；', ';', '。', '！', '!'])
        && (["是否影响", "会不会影响", "是否会影响"].iter().any(|word| {
            text.rsplit_once(word).is_some_and(|(_, tail)| {
                !tail
                    .trim_end_matches(['？', '?'])
                    .contains(['，', ',', '？', '?'])
            })
        }) && has(&[
            "这次",
            "本次",
            "当前",
            "你给我",
            "刚才",
            "刚刚",
            "看上去",
            "看起来",
        ]) && has(&[
            "提交", "合并", "上线", "发版", "发布", "验收", "部署", "构建",
        ]) || lower.ends_with('?')
            && lower.contains(" affect ")
            && ["will this ", "does this ", "could this "]
                .iter()
                .any(|s| lower.starts_with(s))
            && ["release", "commit", "merge", "deployment", "build"]
                .iter()
                .any(|s| lower.contains(s)))
        && !has(&[
            "还是",
            "规则",
            "每次",
            "所有",
            "应该",
            "请",
            "修复",
            "否则",
            "不能",
            "不再",
            "新增",
            "删除",
            "移除",
            "调整",
            "修改为",
        ])
        && ![" or ", " if ", " should ", " please ", " when "]
            .iter()
            .any(|s| lower.contains(s));
    (impact || (examples || diagnostic) && !has(&["验收", "规范"]))
        && !has(&[
            "记住",
            "以后",
            "约定",
            "默认",
            "必须",
            "要求",
            "禁止",
            "不要",
            "只用",
            "改为",
            "改成",
            "优先",
            "统一",
            "保留",
            "需要",
            "例外",
            "验证",
            "除非",
            "仅当",
            "如果",
            "请用",
            "使用的",
            "采用",
            "固定",
            "不得",
            "不允许",
            "改用",
            "决定",
        ])
        && !["remember", "must ", "always ", "never "]
            .iter()
            .any(|s| lower.contains(s))
}

impl Task {
    // A navigation group is not a knowledge identity. Keep member scopes,
    // confirmations, evidence, and actions independent even for related rules.
    pub(in crate::task_memory) fn knowledge_section(&self, sources: &[&Source]) -> Option<Value> {
        if !identity::editable(self) || self.entries.is_empty() {
            return None;
        }
        let source = sources.first()?;
        if sources.iter().any(|s| {
            s.project_id != self.project_id || s.root != source.root || s.branch != source.branch
        }) {
            return None;
        }
        let name = if self.topic.as_ref()?.standard {
            let suffix =
                |value: &str| self.title == value || self.title.ends_with(&format!(" · {value}"));
            if suffix("导航 · 空间切换与标识")
                || suffix("侧栏 · 空间切换与账户菜单")
                || suffix("账户菜单 · 切换入口")
                || suffix("主题切换入口")
            {
                "导航与账户切换"
            } else if suffix("详情页 · 列表与分栏布局") || suffix("编辑 · 默认入口")
            {
                "详情展示与编辑"
            } else if self.title.starts_with("页面布局 · ") {
                "页面类型与布局规范"
            } else if suffix("表格 · 边框颜色") {
                "表格与控件边框"
            } else {
                return None;
            }
        } else if self.title.ends_with(" · 边框")
            && self.entries.iter().any(|e| {
                let text = e.text.to_ascii_lowercase();
                (text.contains("border") || text.contains("边框"))
                    && ["表格", "表单", "table", "input", "select", "checkbox"]
                        .iter()
                        .any(|token| text.contains(token))
            })
        {
            "表格与控件边框"
        } else {
            return None;
        };
        let scope = (&self.project_id, &source.root, &source.branch, name);
        let id = Sha256::digest(serde_json::to_vec(&scope).ok()?);
        Some(json!({"id":format!("{id:x}"),"title":name}))
    }
}

// A missing object must not come from a model guess. These fragments still
// exist in their source conversation, but cannot be standalone project rules.
pub(super) fn fragment(text: &str) -> bool {
    let body = text
        .split_once("## My request:")
        .map_or(text, |(_, s)| s)
        .split("<image")
        .next()
        .unwrap_or("")
        .trim();
    if body.contains("必须") || body.contains("默认") || body.contains("统一") {
        return false;
    }
    (body.contains("参考这种") && (body.contains("灵感") || body.contains("https://")))
        || ((body.contains("再帮我检查") || body.contains("再帮我看"))
            && (body.contains("其他几个") || body.contains("有没有类似")))
        || (body.chars().count() <= 36
            && !body.chars().any(char::is_uppercase)
            && ![
                "表格",
                "导航",
                "按钮",
                "侧栏",
                "菜单",
                "输入框",
                "页面",
                "列表",
                "搜索",
                "详情",
                "抽屉",
                "弹窗",
            ]
            .iter()
            .any(|s| body.contains(s))
            && ((body.starts_with("另外") && body.contains("不一致"))
                || body.starts_with("收起时") && body.contains("间距")))
}

// A complete, named request can survive extraction variance. Keep it as an
// unconfirmed discussion when the model omitted it, never an approval.
pub(super) fn preserve(facts: &mut Vec<Fact>, rows: &[Candidate], pending: Option<&str>) {
    for (i, row) in rows.iter().enumerate() {
        // A single literal assignment has no task state. Do not let a model
        // change its identity by calling it progress or by quoting only the
        // value. A real outstanding check in the reply takes precedence.
        if !row.truncated
            && pending != Some(row.key.as_str())
            && let Some(body) = request(&row.text)
            && let Some((name, _)) = assignment(body)
        {
            facts.retain(|f| f.n != i + 1);
            facts.push(Fact {
                n: i + 1,
                title: name.to_owned(),
                kind: "decision".into(),
                field: name.to_owned(),
                quote: body.to_owned(),
                summary: "用户指定的取值，实施情况待核对。".into(),
            });
            continue;
        }
        if !row.truncated
            && pending != Some(row.key.as_str())
            && let Some(body) = request(&row.text)
            && table_state(body).is_some()
            && let Some(title) = label(body)
            && !facts.iter().any(|f| {
                f.n == i + 1
                    && f.kind == "decision"
                    && body.contains(f.quote.trim())
                    && f.quote.trim() != body
            })
            && ["mock ", "复现", "测试页面", "reproduce ", "repro "]
                .iter()
                .any(|word| body.to_ascii_lowercase().contains(word))
            && !["必须", "以后", "统一", "决定", "always ", "must "]
                .iter()
                .any(|word| body.to_ascii_lowercase().contains(word))
        {
            facts.retain(|f| f.n != i + 1);
            facts.push(Fact {
                n: i + 1,
                title,
                kind: "inquiry".into(),
                quote: body.into(),
                field: "交互条件".into(),
                summary: "核对组件在组合条件下的行为，复现数据不作为默认值。".into(),
            });
            continue;
        }
        if row.truncated
            || fragment(&row.text)
            || facts.iter().any(|f| {
                f.n == i + 1 && !f.quote.trim().is_empty() && row.text.contains(f.quote.trim())
            })
        {
            continue;
        }
        let Some(body) = request(&row.text) else {
            continue;
        };
        let Some(title) = label(body) else { continue };
        if !shared(&title, body)
            && table_state(body).is_none()
            && !["切换", "区分", "默认", "统一", "如果", "布局", "选中"]
                .iter()
                .any(|s| body.contains(s))
        {
            continue;
        }
        facts.push(Fact {
            n: i + 1,
            title,
            kind: "inquiry".into(),
            field: "用户原话".into(),
            quote: body.into(),
            summary: "需结合项目资料核对适用范围。".into(),
        });
    }
}

pub(super) fn anchor<'a>(f: &Fact, row: &'a Candidate, quote: &str) -> Option<(String, &'a str)> {
    if row.truncated
        || f.kind == "progress"
        || series::dedicated(&f.title)
        || protocol(&row.text).is_some()
        || alternatives(&row.text).is_some()
    {
        return None;
    }
    let body = request(&row.text)?;
    if !body.contains(quote) && quote != row.text.trim() {
        return None;
    }
    let title = label(body)?;
    (validated(&title, 80).ok()? == title).then_some((title, body))
}

fn direction(value: &str) -> Option<&'static str> {
    let mut matched = ["顶部", "底部", "左侧", "右侧", "上方", "下方"]
        .into_iter()
        .filter(|s| value.contains(s));
    let id = matched.next()?;
    (matched.next().is_none() && value.matches(id).count() == 1).then_some(id)
}

impl Entry {
    // The original before/after pair stays available in the reader. Only
    // mask the revised part of a mixed turn, without paraphrasing the rest.
    pub(in crate::task_memory) fn earlier_requirement(&self) -> String {
        self.retained_requirement()
            .unwrap_or_else(|| "同一属性的旧值已省略，仅以后续用户要求为准。".into())
    }

    // Keep the verifier's input unchanged. In a handoff an explicit trailing
    // prohibition can otherwise be mistaken for the value that was replaced.
    pub(in crate::task_memory) fn handoff_requirement(&self) -> Option<String> {
        if let Some((action, limit)) = self.text.rsplit_once(['，', ',', '；', ';'])
            && let Some(old) = direction(action)
            && ["不要用", "不要使用", "不得使用", "禁止使用"]
                .iter()
                .any(|s| limit.trim_start().starts_with(s))
            && !self.text.contains(['。', '\n', '「', '」', '“', '”', '"'])
            && !["当", "除外", "但是", "否则", "仅限", "只限", "除非"]
                .iter()
                .any(|s| self.text.contains(s))
            && assignment(&self.text).is_none()
        {
            let action = action.replacen(old, "〔按最新方向〕", 1);
            return Some(format!(
                "仅更改方向。原方向未提供。「{action}」\n- 【本场景仍适用的禁止项 · 与方向变更无关】「{}」",
                limit.trim()
            ));
        }
        self.retained_requirement()
    }

    fn retained_requirement(&self) -> Option<String> {
        if assignment(&self.text).is_some() {
            return None;
        }
        Some(direction(&self.text).map_or_else(
            || self.text.clone(),
            |old| {
                format!(
                    "仅更改方向，原句中的其他要求和限制继续适用。「{}」",
                    self.text.replacen(old, "〔按最新方向〕", 1)
                )
            },
        ))
    }
}

// An amendment to one property does not retire the rest of that turn.
// Report both original keys, never an invented diff or inferred approval.
impl Task {
    // Surface contrastive wording as an attributed quote, never as a derived
    // current rule. Include the preceding clause to preserve its scope.
    pub(super) fn user_boundaries(&self) -> Vec<&str> {
        let mut result = Vec::new();
        let amendments = self.amendments();
        for e in self.entries.iter().rev().filter(|e| e.author == "用户") {
            for sentence in e.text.split(['。', '；', ';', '\n']) {
                if sentence.contains(['?', '？']) {
                    continue;
                }
                let lower = sentence.to_ascii_lowercase();
                let Some(at) = [
                    "不是把",
                    "而不是",
                    "并非",
                    "不要用",
                    "不要使用",
                    "不得使用",
                    "do not use ",
                    "instead of ",
                    "rather than ",
                ]
                .iter()
                .filter_map(|s| lower.find(s))
                .min() else {
                    continue;
                };
                let prefix = sentence[..at].trim_end_matches([' ', '，', ',']);
                let start = if amendments.iter().any(|(old, _)| *old == e.key) {
                    at
                } else {
                    prefix
                        .rsplit_once(['，', ','])
                        .map_or(0, |(_, v)| prefix.len() - v.len())
                };
                let end = sentence[at..]
                    .find(['，', ','])
                    .map_or(sentence.len(), |i| at + i);
                let text = sentence[start..end].trim();
                if (6..=150).contains(&text.chars().count()) && !result.contains(&text) {
                    result.push(text);
                    if result.len() == 2 {
                        return result;
                    }
                }
            }
        }
        result
    }

    pub(in crate::task_memory) fn amendments(&self) -> Vec<(&str, &str)> {
        if !self.automatic
            || self.topic.is_none()
            || self.progress_only()
            || self.auto_use.paused
            || self.review == Some(decisions::Review::Withdrawn)
            || !self.expired_keys(maintenance::today()).is_empty()
        {
            return Vec::new();
        }
        self.entries
            .windows(2)
            .filter_map(|pair| {
                let (old, new) = (&pair[0], &pair[1]);
                if old
                    .at
                    .as_deref()
                    .is_none_or(|at| chrono::DateTime::parse_from_rfc3339(at).is_err())
                    || !newer(new, old)
                    || [old, new]
                        .iter()
                        .any(|e| e.author != "用户" || e.text.contains(['?', '？']) || e.corrected)
                {
                    return None;
                }
                if let (Some((a, x)), Some((b, y))) = (assignment(&old.text), assignment(&new.text))
                {
                    return (a == b && x != y).then_some((old.key.as_str(), new.key.as_str()));
                }
                // Only a complete single-valued assignment can supersede
                // across sessions. A direction alone needs the original thread.
                if old.session_id != new.session_id {
                    return None;
                }
                let suffix = [
                    "我希望默认",
                    "默认改为",
                    "默认改成",
                    "改为",
                    "改成",
                    "更正为",
                    "还是用",
                ]
                .into_iter()
                .find_map(|s| new.text.strip_prefix(s))?;
                if !direction(suffix)
                    .is_some_and(|d| suffix.trim_start_matches(['在', '从']).starts_with(d))
                    || new.text.chars().count() > 42
                    || [
                        "如果", "除非", "可以", "是否", "暂时", "建议", "不再", "仅在", "只在",
                        "仅当",
                    ]
                    .iter()
                    .any(|w| old.text.contains(w) || new.text.contains(w))
                    || new.text.contains("不要")
                {
                    return None;
                }
                let (prefix, _) = old.text.split_once(direction(&old.text)?)?;
                if ["不要", "避免", "禁止", "不能", "不在", "不从"]
                    .iter()
                    .any(|w| prefix.contains(w))
                {
                    return None;
                }
                let shared = ["弹出", "展开", "对齐", "停靠", "浮出"]
                    .iter()
                    .any(|s| old.text.contains(s) && new.text.contains(s));
                (shared && direction(&old.text)? != direction(&new.text)?)
                    .then_some((old.key.as_str(), new.key.as_str()))
            })
            .collect()
    }
}
