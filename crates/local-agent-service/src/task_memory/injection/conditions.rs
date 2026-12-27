//! Parse bounded state changes from the current question. Only facts computed
//! from verified file references and typed state are eligible for transmission.
use super::{MARK, Task, confidence::Reason, history::Formula};
use regex::Regex;
use std::sync::LazyLock;
#[cfg(test)]
mod tests;

macro_rules! re {
    ($expr:literal) => {{
        static RE: LazyLock<Regex> = LazyLock::new(|| Regex::new($expr).expect("static pattern"));
        &*RE
    }};
}

mod compare;
mod review;
pub(in crate::task_memory) use review::check;
pub(super) use review::{Answer, seal, turn};

pub(super) fn related(t: &Task, reason: Reason) -> bool {
    t.automatic
        && !t.task_only()
        && t.topic.as_ref().and_then(|topic| topic.calculation()) == Some(reason)
}

pub(super) fn recognize(raw: &str) -> Option<Reason> {
    if raw.len() > 2400
        || raw.chars().count() > 800
        || raw.contains("~~~")
        || raw.contains("\x60\x60\x60")
    {
        return None;
    }
    let s = raw.to_ascii_lowercase();
    let sidebar = re!(r"侧栏|侧边栏|sidebar|notificationbell|手机[、与和]桌面").is_match(&s)
        && re!(r"告警|通知|未读|已读|notificationbell|\b(?:alerts?|notifications?|unread|read)\b").is_match(&s)
        && re!(r"折叠|展开|收起|设备|手机|移动端|桌面|电脑|\b(?:phone|mobile|desktop|expanded?|collapsed?|ismobile)\b").is_match(&s)
        && re!(r"组件|接收|计数|传值|数量|传入|参数|属性|未读|\b(?:components?|props?|recipients?|values?|unread|count)\b").is_match(&s);
    let layout = re!(r"列表|页签|独立字段|表头|列标题|工具栏|\b(?:tabs?|lists?|rows?|toolbar)\b").is_match(&s)
        && re!(r"滚动|宽屏|窄屏|分栏|左栏|详情栏|大屏|\b(?:layout|scroll\w*|narrow|wide)\b").is_match(&s)
        && re!(r"字段|筛选|纯列表|空列表|计数|详情|键值|负责人|\b(?:fields?|filters?|toolbar|list only|independent)\b").is_match(&s);
    match (sidebar, layout) {
        (true, false) => Some(Reason::ProjectSidebar),
        (false, true) => Some(Reason::ProjectLayout),
        _ => None,
    }
}

// "Switch to desktop" can describe a UI transition. Only exempt that
// phrase for a sidebar calculation, keeping every other override intact.
pub(super) fn device_transition(raw: &str) -> bool {
    if recognize(raw) != Some(Reason::ProjectSidebar) {
        return false;
    }
    let device = re!(r"(?i)\bswitch to (?:a |the )?(?:desktop|phone|mobile)\b");
    device.is_match(raw) && !super::intent::overrides(&device.replace_all(raw, "device"))
}

pub(super) fn render(formula: &Formula, raw: &str) -> Option<String> {
    note(&calculate(formula, raw).result)
}

struct Calculation {
    result: String,
    facts: Vec<Fact>,
}

enum Fact {
    Step {
        index: usize,
        side: Option<bool>,
        target: String,
        value: u32,
        phone: bool,
        open: bool,
    },
    Changes {
        side: Option<bool>,
        count: usize,
    },
    Panel {
        label: String,
        split: bool,
        failed: bool,
        empty: bool,
        zero: bool,
    },
}

fn calculate(formula: &Formula, raw: &str) -> Calculation {
    let text = raw.trim().trim_matches('"').to_ascii_lowercase();
    match formula {
        Formula::Sidebar(targets) => sidebar(&text, targets),
        Formula::Layout(width) => layout(&text, *width),
    }
}

fn note(result: &str) -> Option<String> {
    let note = format!(
        "{MARK}\n【项目条件核对】本题所附资料，依据当前项目文件计算，未运行界面，不含操作授权。条件相符时可直接引用以下结果。核对提议时以计算为准，保留每行的对象和结论。\n{result}\n[历史参考结束]\n\n"
    );
    (note.len() <= super::LIMIT).then_some(note)
}

fn sidebar(s: &str, targets: &[String; 4]) -> Calculation {
    if let Some((mut lines, facts)) = trace(s, targets) {
        // Keep the concrete result self-contained. Inverse reasoning about
        // other possible inputs can contradict an explicitly given state.
        lines.push("读状态只影响数值。数值改变不算更换接收方。传值无法证明屏幕实显数字。".into());
        return Calculation {
            result: lines.join("\n"),
            facts,
        };
    }
    let mut lines = vec![
        format!(
            "手机收起 → {}；手机展开 → {}；桌面收起 → {}；桌面展开 → {}。",
            targets[0], targets[1], targets[2], targets[3]
        ),
        "一个接收方可对应多种状态，反推时列全。已读传 0，未读传告警总数。".into(),
    ];
    lines.push("接收方只比较相邻组件和属性，起点不算更换。0 可能来自已读或未读且总数为零。传值无法证明屏幕实显数字。".into());
    Calculation {
        result: lines.join("\n"),
        facts: vec![],
    }
}

fn flag(yes: bool, no: bool, prior: Option<bool>) -> Option<bool> {
    match (yes, no) {
        (true, false) => Some(true),
        (false, true) => Some(false),
        (false, false) => prior,
        _ => None,
    }
}

#[derive(Clone, Copy)]
struct Step {
    mobile: bool,
    open: bool,
    read: bool,
    total: u32,
}

fn trace(s: &str, targets: &[String; 4]) -> Option<(Vec<String>, Vec<Fact>)> {
    let mut steps: Vec<Step> = Vec::new();
    let mut parallel = false;
    let chunks = re!(
        r"[。；;\n→?!？]|\.\s+|\b(?:then|next|after that|finally)\b|随后|接着|然后|，?再(?:次)?"
    )
    .split(s);
    for part in chunks {
        let part = part.trim_matches([' ', '.', ',', '，', '、']);
        if part.is_empty() {
            continue;
        }
        // Do not execute a proposed answer or output instructions as events.
        if re!(r"^(?:trace|explain|show|give|which|why|how|what|can|does|is|should|list|answer|someone|somebody|a (?:colleague|reviewer|teammate) counts?|(?:[a-z]+ ){1,4}(?:says?|claims?|thinks?|predicts?|concludes?|assumes?|suggests?|expects?))\b|^(?:有人|他说|评审|同事|请|逐端|分别写|列出|只用|仅用|只变|输出|写出|给出)").is_match(part){break;}
        if steps.len()>=12 || re!(r"\b(?:not|never|unless|or|if|toggle|neither|except for|decrease|increase|add|remove|more|another|extra|fewer|additional)\b|不确定|不要|并非|假如|如果|或者|新增|增加|减少|删除|(?:不|未)(?:展开|折叠|收起)|[+-]\d|\d[.,]\d|\d{9}").is_match(part){return None;}
        let mobile = re!(r"\b(?:phone|mobile|ismobile\s*=\s*true)\b|手机|移动端").is_match(part);
        let desktop = re!(r"\b(?:desktop|ismobile\s*=\s*false)\b|桌面|电脑").is_match(part);
        let open=re!(r"\b(?:expand(?:ed)?|reopen(?:ed)?|open\s*=\s*true|open the sidebar|sidebar (?:is |starts )?open)\b|展开").is_match(part);
        let closed = re!(r"\b(?:collapsed?|closed|open\s*=\s*false)\b|收起|折叠").is_match(part);
        let read = re!(r"\bread\s*=\s*true\b|\bmark(?:ed)? (?:it |them |all )?(?:as )?read\b|已读")
            .is_match(part);
        let unread = re!(r"\bread\s*=\s*false\b|\bunread\b|未读").is_match(part);
        let mut counts=re!(r"(?:^|[^a-z0-9_.,+-])([0-9]{1,8})\s*(?:(?:unread )?(?:alerts?|notifications?)\b|条(?:未读)?(?:通知|告警|消息))").captures_iter(part);
        let count = counts.next();
        if counts.next().is_some()
            || !(mobile || desktop || open || closed || read || unread || count.is_some())
        {
            return None;
        }
        if mobile && desktop {
            if !steps.is_empty()
                || !re!(r"手机[、和与]桌面|桌面[、和与]手机|(?:phone|mobile) and desktop")
                    .is_match(part)
            {
                return None;
            }
            parallel = true;
        } else if parallel && (mobile || desktop) {
            return None;
        }
        let prev = steps.last();
        steps.push(Step {
            mobile: flag(mobile, desktop && !parallel, prev.map(|p| p.mobile))?,
            open: flag(open, closed, prev.map(|p| p.open))?,
            read: flag(read, unread, prev.map(|p| p.read))?,
            total: match count {
                Some(c) => c[1].parse().ok()?,
                None => prev?.total,
            },
        });
    }
    if steps.is_empty() {
        return None;
    }
    let mut lines = vec![];
    let mut facts = vec![];
    for side in 0..=usize::from(parallel) {
        let device = parallel.then_some(side == 0);
        let mut changes = Vec::new();
        let mut last = None;
        let mut previous_value = None;
        for (i, s) in steps.iter().enumerate() {
            let phone = if parallel { side == 0 } else { s.mobile };
            let name = &targets[usize::from(!phone) * 2 + usize::from(s.open)];
            let changed = last.is_some_and(|p| p != name);
            if changed {
                changes.push(format!("{}→{}", i, i + 1));
            }
            last = Some(name);
            let value = if s.read { 0 } else { s.total };
            facts.push(Fact::Step {
                index: i + 1,
                side: device,
                target: name.clone(),
                value,
                phone,
                open: s.open,
            });
            let prior = previous_value.replace(value);
            let cause = if s.read {
                "已读传零，"
            } else if s.total == 0 {
                "未读但总数为零，"
            } else {
                ""
            };
            lines.push(format!(
                "{}. {}{}，{} → {}={}（{cause}{}）",
                i + 1,
                if phone { "手机" } else { "桌面" },
                if s.open { "展开" } else { "收起" },
                if s.read { "已读" } else { "未读" },
                name,
                value,
                if i == 0 {
                    "起点"
                } else if changed {
                    "换接收方，计 1 次"
                } else if prior != Some(value) {
                    "仅数值变，接收方不变，不计次"
                } else {
                    "接收方不变"
                }
            ));
        }
        let label = if !parallel {
            ""
        } else if side == 0 {
            "手机"
        } else {
            "桌面"
        };
        let edges = if changes.is_empty() {
            String::new()
        } else {
            format!("，仅发生在 {}", changes.join("、"))
        };
        facts.push(Fact::Changes {
            side: device,
            count: changes.len(),
        });
        lines.push(format!("{label}接收方共更换 {} 次{edges}。", changes.len()));
    }
    Some((lines, facts))
}

// Interpret each panel separately. Never attach an amount, a successful
// response, or a count of zero to a panel just because its neighbour has one.
fn layout(s: &str, width: u16) -> Calculation {
    let split = format!(
        "宽屏左 {width}rem 详情、右列表，两栏独立滚动。窄屏先列表后详情，共用 PageBody 滚动。"
    );
    let single = "宽屏单栏列表占满正文，正文滚动。窄屏只有列表，正文滚动。";
    let (mut result,facts)=panels(s,&split,single).unwrap_or_else(||(format!(
        "有本页签独立字段 → {split}\n无独立字段或只有列、筛选、工具栏 → {single}\n独立字段的真实零值保留显示，工具栏计数留在列表。成功零行显示空态，请求失败单独报错。"
    ),vec![]));
    result.push_str("\n栏数只看该页签有无独立字段，不按行数分栏。不挪用摘要，不把行数当字段值，不补写未提供的计数。");
    Calculation { result, facts }
}

fn panels(s: &str, split: &str, single: &str) -> Option<(String, Vec<Fact>)> {
    let input=re!(r"评审|有人|同事|审核人|建议|请给|分别写|分别给|逐一|每步|[?？]|\b(?:a (?:reviewer|teammate|colleague)|give|explain|describe|show)\b").split(s).next()?;
    let labels = re!(r"甲|乙|丙|丁|\btab [a-d]\b|第[一二三四]步");
    let mut parts = labels.find_iter(input).peekable();
    let initial = &input[..parts.peek()?.start()];
    let prior = re!(r"可独立展示的([\p{Han}]{1,10}?)[和与，。]").captures(initial);
    let mut rows = Vec::new();
    let mut facts = Vec::new();
    let mut seen = Vec::new();
    while let Some(m) = parts.next() {
        let label = m.as_str();
        let step = label.starts_with('第');
        if rows.len() >= 4
            || seen.contains(&label)
            || step != seen.first().is_some_and(|s: &&str| s.starts_with('第')) && !rows.is_empty()
            || step && label != ["第一步", "第二步", "第三步", "第四步"][rows.len()]
        {
            return None;
        }
        seen.push(label);
        let p = input[m.end()..parts.peek().map_or(input.len(), |m| m.start())].trim();
        if re!(r"可能|假设|如果|并非|不是|不含|未失败|没有报错|无报错|不为空|不保留|不移除|未移除|未保留|只移除|仅移除|部分|是否|不再|取消|\b(?:if|not|might|unless|without)\b").is_match(p){return None;}
        let clean = re!(r"移除(?:全部|所有)?独立字段|没有独立字段|没有自己的字段").replace(p, "");
        let has=re!(r"有自己的(?:退款|未结|独立)?(?:字段|详情|金额|额度|余额|负责人|附加键值|配额|账期)|有独立(?:字段|金额|详情|键值|属性)|独立字段值|保留独立字段|\bhas (?:its own (?:independent )?|an independent )[\w -]{0,26}field\b").is_match(&clean)
            || prior.as_ref().is_some_and(|c|p.contains(&format!("保留{}",&c[1])));
        let none=clean!=p || re!(r"纯列表|(?:无|不存在)(?:独立|详情)字段|只有(?:表头|筛选|列)|列标题.{0,12}工具栏|\b(?:list only|no (?:independent |detail )?fields?|only (?:columns|filters|a toolbar))\b").is_match(p);
        let failed = re!(r"失败|报错|\bfailed\b").is_match(p);
        let empty = re!(r"零行|没有行|列表为空|\[\]|(?:^|[^0-9.])0\s*(?:rows\b|行|条)").is_match(p);
        if has == none
            || clean.contains("移除")
            || failed && re!(r"成功|正常返回|\bsuccess").is_match(p)
            || empty && re!(r"[1-9]\d*\s*(?:rows\b|行|条)").is_match(p)
        {
            return None;
        }
        let status = if failed {
            "列表请求失败，单独报错，行数未知，不作空态或零计数。"
        } else if empty {
            "列表为零行，列表区空态。"
        } else {
            ""
        };
        let field_zero=re!(r"(?:字段(?:值)?|额度|金额|配额|余额|field)\s*(?:为|是|=|set to|of|is)?\s*0(?:[，。、；,. ]|$)").is_match(p);
        let fact = if has {
            if field_zero {
                "保留独立字段并显示字段值 0。"
            } else if empty {
                "保留独立字段，0 是行数，独立字段具体值未知。"
            } else {
                "保留独立字段。"
            }
        } else if !failed
            && re!(r"(?:工具栏的?计数|(?:toolbar )?count(?:er)?)\s*(?:为|是|=|of|at)?\s*0\b")
                .is_match(p)
        {
            "无独立字段，工具栏计数 0 留在列表，不单设栏。"
        } else {
            "无独立字段，不能加详情栏。"
        };
        facts.push(Fact::Panel {
            label: label.to_owned(),
            split: has,
            failed,
            empty: empty && !failed,
            zero: has && field_zero,
        });
        rows.push(format!(
            "{label} · {fact}{status}{}",
            if has { split } else { single }
        ));
    }
    Some((rows.join("\n"), facts))
}
