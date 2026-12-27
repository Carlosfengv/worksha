//! Compare only explicit, scoped claims. Never pass answer text, arbitrary
//! identifiers, unmatched numbers or model-supplied markup to the UI.
use super::{Fact, Formula, LazyLock, Regex};
use serde_json::{Value, json};

#[derive(Default)]
struct Report {
    total: usize,
    checked: usize,
    differences: Vec<Value>,
}

impl Report {
    fn compare(&mut self, label: &str, expected: &str, observed: Option<String>) {
        self.total += 1;
        if let Some(actual) = observed {
            self.checked += 1;
            if actual != expected {
                self.differences
                    .push(json!({"label":label,"expected":expected,"observed":actual}));
            }
        }
    }
}

// A contradiction takes precedence over an earlier correct claim. This is
// deliberately not a fuzzy similarity score or a vote across sentences.
fn pick<T: PartialEq>(items: impl Iterator<Item = T>, expected: &T) -> Option<T> {
    let mut found = None;
    for item in items {
        if item != *expected {
            return Some(item);
        }
        found = Some(item);
    }
    found
}

fn uncertain(s: &str) -> bool {
    re!(r#"(?i)[?？“”「」"]|(?:同事|有人|评审|提议|假设|如果|无法|并非|不是|不应|不对|错误示例|不成立|说法|声称|可能|若|假如|而非)|\b(?:not|never|wrong|instead|if|maybe|might|claims?|says?|suggests?|would|could|incorrect)\b"#).is_match(s)
}

fn step(line: &str) -> Option<(usize, &str)> {
    let caps = re!(r"(?i)^[\s#|·-]*(?:(?:step\s*|第\s*)([0-9]{1,2})\s*(?:步|[.、:：|)]|\s)|([0-9]{1,2})\s*[.、:：|)]|([①②③④⑤⑥⑦⑧⑨⑩⑪⑫]))").captures(line)?;
    let index = if let Some(c) = caps.get(3) {
        c.as_str().chars().next()? as usize - '①' as usize + 1
    } else {
        caps.get(1).or_else(|| caps.get(2))?.as_str().parse().ok()?
    };
    let rest = line[caps.get(0)?.end()..].trim_start();
    (!rest.starts_with(['→', '-']) && !uncertain(rest)).then_some((index, rest))
}

fn receiver<'a>(line: &str, targets: &'a [String; 4]) -> Option<(&'a str, Option<u32>)> {
    let mut matches = re!(
        r"(?:^|[^A-Za-z0-9_.])([A-Za-z_][A-Za-z0-9_]{0,47}\.(?:value|count))(?:$|[^a-zA-Z0-9_])"
    )
    .captures_iter(line);
    let m = matches.next();
    if matches.next().is_some()
        || re!(r"不(?:是|用|传|为|等于)|不能|非零|不该|应改|改成|改为|→.*→").is_match(line)
    {
        return None;
    }
    let (name, end) = if let Some(m) = m {
        (
            targets.iter().find(|t| t.as_str() == &m[1])?,
            m.get(1)?.end(),
        )
    } else {
        // Separated component and property must form a verified pair too.
        let m = re!(r"(?:接收方(?:仍为|变为|为|是)|组件(?:为|是)?)\s*([A-Za-z_][A-Za-z0-9_]{0,47})[，,]\s*(?:prop\s*(?:为|是|=)\s*)?(value|count)").captures(line)?;
        (
            targets
                .iter()
                .find(|t| t.split_once('.') == Some((&m[1], &m[2])))?,
            m.get(2)?.end(),
        )
    };
    let tail = &line[end..];
    let value = re!(
        r"(?i)^\s*(?:[=＝：:|]|为|传入|→|is )\s*([0-9]{1,8})(?:$|[\s|()（），。；;、]|[.,](?:\s|$))"
    )
    .captures(tail)
    .and_then(|v| v[1].parse().ok());
    Some((name, value))
}

fn device(line: &str) -> Option<bool> {
    super::flag(
        re!(r"(?i)手机|移动端|\b(?:phone|mobile)\b").is_match(line),
        re!(r"(?i)桌面|电脑|\bdesktop\b").is_match(line),
        None,
    )
}

// A device and open state can identify an unnumbered row only when the
// trace visits it exactly once. No position-based guessing across omissions.
fn snapshot(line: &str, facts: &[Fact]) -> Option<usize> {
    if uncertain(line) {
        return None;
    }
    let phone = device(line)?;
    let open = super::flag(
        re!(r"(?i)展开|\bexpanded\b").is_match(line),
        re!(r"(?i)收起|折叠|\bcollapsed\b").is_match(line),
        None,
    )?;
    let mut steps = facts.iter().filter_map(|fact| match fact {
        Fact::Step {
            index,
            phone: p,
            open: o,
            ..
        } if *p == phone && *o == open => Some(*index),
        _ => None,
    });
    let first = steps.next()?;
    steps.next().is_none().then_some(first)
}

fn sidebar(targets: &[String; 4], facts: &[Fact], text: &str, report: &mut Report) {
    let mut rows = Vec::new();
    let mut totals = Vec::new();
    let mut heading = None;
    for line in text.split(['\n', '；', ';', '。']).map(str::trim) {
        if re!(r"(?i)^#*\s*(?:手机端?|移动端|桌面端?|desktop|phone|mobile)\s*[:：]?$")
            .is_match(line)
        {
            heading = device(line);
            continue;
        }
        let side = device(line).or(heading);
        let first = re!(r"^(?:初始|起点|最初|开始时|initially)\s*[:：,，]").is_match(line);
        if let Some((index, body)) = step(line)
            .or_else(|| (first && !uncertain(line)).then_some((1, line)))
            .or_else(|| snapshot(line, facts).map(|i| (i, line)))
        {
            if let Some(pair) = receiver(body, targets) {
                rows.push((index, side, pair));
            }
            continue;
        }
        let clause = line.split('，').next().unwrap_or("");
        if !uncertain(line) && !clause.contains('第') && !clause.contains('不') &&
            let Some(cap) = re!(r"(?i)^(?:[\s#-]*(?:桌面端?|手机端?|移动端)?(?:(?:接收方|接收组件)(?:一共|总共|共计|共)?(?:切换|更换|变化|改变|换)(?:了|共计|共)?|(?:一共|总共|共计|共)更换接收方)\s*|(?:the )?recipient changes?\s+)([0-9]{1,2})\s*(?:次|times?\b)").captures(clause) {
            totals.push((side,cap[1].to_owned()));
        }
    }
    let prefix = |side| match side {
        Some(true) => "手机",
        Some(false) => "桌面",
        None => "",
    };
    for fact in facts {
        match fact {
            Fact::Step {
                index,
                side,
                target,
                value,
                ..
            } => {
                let label = format!("{}第 {index} 步", prefix(*side));
                let pairs = rows
                    .iter()
                    .filter(|(i, d, _)| i == index && (side.is_none() || d == side))
                    .map(|r| r.2);
                let name = pick(pairs.clone().map(|p| p.0), &target.as_str());
                report.compare(
                    &format!("{label} · 接收方"),
                    target,
                    name.map(str::to_owned),
                );
                let number = pick(
                    pairs.filter_map(|p| (p.0 == target).then_some(p.1).flatten()),
                    value,
                );
                report.compare(
                    &format!("{label} · 传值"),
                    &value.to_string(),
                    number.map(|n| n.to_string()),
                );
            }
            Fact::Changes { side, count } => {
                let observed = pick(
                    totals
                        .iter()
                        .filter(|(d, _)| side.is_none() || side == d)
                        .map(|(_, n)| n.clone()),
                    &count.to_string(),
                );
                report.compare(
                    &format!("{}接收方更换次数", prefix(*side)),
                    &count.to_string(),
                    observed,
                );
            }
            _ => {}
        }
    }
}

fn panels(facts: &[Fact], text: &str, report: &mut Report) {
    let text = text.to_ascii_lowercase();
    // Mentions inside a field description ("乙不能套用甲的金额") are
    // not headings. Only a new sentence, table cell or heading can switch panels.
    let mut labels = re!(r"甲|乙|丙|丁|\btab [a-d]\b|第[一二三四]步")
        .find_iter(&text)
        .filter(|m| {
            let before = text[..m.start()]
                .rsplit(['。', '；', ';', '\n', '|'])
                .next()
                .unwrap_or("");
            let prefix = before.trim_matches([' ', '#', '-', '·', '\t']);
            prefix.is_empty()
                || re!(r"^(?:宽屏|窄屏|wide|narrow|有无独立字段)\s*[:：]$").is_match(prefix)
        })
        .peekable();
    let mut sections = Vec::new();
    while let Some(m) = labels.next() {
        let body = &text[m.end()..labels.peek().map_or(text.len(), |n| n.start())];
        if body.starts_with(['和', '与', '、']) {
            continue;
        }
        let narrow = re!(r"(?:窄屏|narrow)\s*[:：]\s*$").is_match(&text[..m.start()]);
        sections.push((m.as_str(), body, narrow));
    }
    for fact in facts {
        let Fact::Panel {
            label,
            split,
            failed,
            empty,
            zero,
        } = fact
        else {
            continue;
        };
        let subjects = sections.iter().filter(|(name, _, _)| *name == label);
        let parts = subjects.clone().map(|(_, body, _)| *body);
        let columns = subjects.filter_map(|(_, body, narrow)| {
            if *narrow {
                return None;
            }
            let wide = re!(r"窄屏|\bnarrow\b|\n\n").split(body).next()?;
            if uncertain(wide) {
                return None;
            }
            let two = re!(r"两栏|双栏|左右分栏|\btwo columns?\b").is_match(wide);
            let one = re!(r"单栏|一栏|单列|\bsingle[ -]column\b").is_match(wide);
            if re!(r"(?:不|无须|不能|无需|禁止).{0,4}(?:两栏|双栏|单栏|一栏|单列)").is_match(wide)
            {
                return None;
            }
            super::flag(two, one, None)
        });
        let kind = |two| if two { "两栏" } else { "单栏" };
        report.compare(
            &format!("{label} · 宽屏布局"),
            kind(*split),
            pick(columns, split).map(|v| kind(v).into()),
        );
        let clauses = || {
            parts.clone().flat_map(|s|s.split(['。','；','，',';','\n'])).filter(|s| {
                !uncertain(s) && !re!(r"不能|不可|不作|不显示|不应|不等于|不代表|不推|推不出|不得|没有依据|无依据|未失败|无报错|非空|未报错|不为空|不算|不表示|禁止|don't|cannot|no error").is_match(s)
            })
        };
        if *failed || *empty {
            let expected = if *failed {
                "请求失败，行数未知"
            } else {
                "成功返回零行"
            };
            let states = clauses().filter_map(|s| {
                let failure =
                    re!(r"请求失败|接口失败|单独报错|行数未知|request failed").is_match(s);
                let empty = re!(
                    r"零行|零条|(?:^|[^0-9])0\s*(?:行|条|rows\b)|显示空态|列表区空态|empty state"
                )
                .is_match(s);
                super::flag(failure, empty, None).map(|f| {
                    if f {
                        "请求失败，行数未知"
                    } else {
                        "成功返回零行"
                    }
                })
            });
            // A later, explicit denial can undo a correct earlier row. Keep
            // the scope narrow: the subject must immediately follow the verb.
            let denial = *empty && text.split(['。','；','\n']).any(|line| {
                !uncertain(line) && re!(r"(?:^|[，,])\s*(?:也)?不能(?:说|确认|认定)(甲|乙|丙|丁|tab [a-d]|第[一二三四]步)(?:的列表)?(?:为|是)(?:零|0)行\s*$")
                    .captures(line).is_some_and(|m| &m[1] == label)
            });
            report.compare(
                &format!("{label} · 列表状态"),
                expected,
                if denial {
                    Some("不能确认零行".into())
                } else {
                    pick(states, &expected).map(str::to_owned)
                },
            );
            if *empty && *split {
                let scope = parts
                    .clone()
                    .flat_map(|s| s.split(['。', '；', '\n']))
                    .filter(|s| !uncertain(s) && !s.contains('不'))
                    .filter_map(|s| {
                        if re!(r"两栏[^。；\n]{0,14}[，,]?(?:均|都)显示空态").is_match(s)
                        {
                            Some("两栏均显示空态")
                        } else if re!(r"(?:列表区|右栏)(?:显示|为)?空态").is_match(s) {
                            Some("仅列表区")
                        } else {
                            None
                        }
                    });
                report.compare(
                    &format!("{label} · 空态范围"),
                    "仅列表区",
                    pick(scope, &"仅列表区").map(str::to_owned),
                );
            }
        }
        if *zero {
            let field = clauses().filter_map(|s| {
                if re!(r"工具栏计数\s*0\s*(?:来自|取自).{0,8}字段").is_match(s) {
                    return Some("将字段值当作工具栏计数".to_owned());
                }
                let m = re!(r"(?:字段(?:值)?|额度|金额|余额|配额|field)\s*(?:为|是|=|显示|is)?\s*([0-9]{1,8})(?:[，。、； ]|[.,](?:\s|$)|$)").captures(s)?;
                Some(m[1].to_owned())
            });
            report.compare(
                &format!("{label} · 独立字段值"),
                "0",
                pick(field, &"0".to_owned()),
            );
        }
    }
}

pub(super) fn apply(formula: &Formula, facts: &[Fact], answer: &str, result: &mut Value) {
    if facts.is_empty() || answer.contains("\x60\x60\x60") || answer.contains("~~~") {
        return;
    }
    let text = answer
        .lines()
        .filter(|s| !s.trim_start().starts_with('>'))
        .collect::<Vec<_>>()
        .join("\n")
        .replace(['*', '\x60'], "");
    let mut report = Report::default();
    match formula {
        Formula::Sidebar(targets) => sidebar(targets, facts, &text, &mut report),
        Formula::Layout(_) => panels(facts, &text, &mut report),
    }
    result["status"] = json!(if !report.differences.is_empty() {
        "conflict"
    } else if report.checked == 0 {
        "unknown"
    } else if report.checked < report.total {
        "partial"
    } else {
        "matched"
    });
    result["checked"] = json!(report.checked);
    result["total"] = json!(report.total);
    result["differences"] = json!(report.differences);
}
