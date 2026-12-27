//! Compare a completed reply with its own attachment. Never use a later
//! retrieval, another answer, or a value suggested in the question as proof.
use super::{attachment, conditions};
use crate::task_memory::{
    Context, Source, Task, activity::Feedback, automatic, confidence::Reason, grounding, handoff,
    history, retrieval,
};
use local_agent_core::sessions::task_memory::ReviewMessage;
use regex::Regex;
use serde_json::{Value, json};
use std::sync::LazyLock;

pub(in crate::task_memory) fn check(
    ctx: &Context<'_>,
    source: &Source,
    rule: &automatic::Rule,
    r: &automatic::Receipt,
    task: &Task,
    messages: &[ReviewMessage],
) -> Option<Value> {
    if r.unrelated
        || r.feedback == Feedback::Irrelevant
        || task.auto_use.paused
        || r.session != source.id
        || r.identity != source.identity
        || !rule.config.agents.contains(&source.agent)
        || !rule.config.recipients.contains(&r.version)
        || !handoff::same_tree(ctx, task, source)
    {
        return None;
    }
    let (question, conditions::Answer::Single(answer)) = conditions::turn(r, messages)? else {
        return None;
    };
    let raw = question.text.as_deref()?;
    let text = answer.text.as_deref()?;
    let (note, context) = match r.reason? {
        Reason::ProjectFact => {
            let fact = history::policy::verified(ctx, rule, task, source)?;
            (
                history::policy::fact_note(raw, &fact),
                json!({"related":fact}),
            )
        }
        Reason::Resume if rule.config.resume_tasks && !r.skip_progress => {
            // A paired receipt belongs to this same send, never to an
            // earlier turn with a similar title or a more recent rule.
            let mut paired = rule.receipts.iter().filter(|other| {
                other.session == r.session
                    && other.identity == r.identity
                    && other.at == r.at
                    && other.version == r.version
                    && other.task != r.task
            });
            let link = if let Some(other) = paired.next() {
                if paired.next().is_some()
                    || other.unrelated
                    || other.feedback == Feedback::Irrelevant
                {
                    return None;
                }
                let item = ctx.checked(&other.task, other.revision).ok()?;
                let reason = other.reason?;
                if reason != Reason::ProjectFact {
                    ctx.evidence(&item).ok()?;
                }
                Some(handoff::Link {
                    version: (&item).into(),
                    reason,
                    value: handoff::resolve(ctx, rule, source, &item, reason)?,
                })
            } else {
                None
            };
            attachment(
                task,
                &source.id,
                rule.config.confirmed_only,
                true,
                link.as_ref(),
                raw,
            )?
        }
        _ => return None,
    };
    if conditions::seal(&rule.id, &source.identity, raw, &note) != *r.calculation.as_ref()? {
        return None;
    }
    let mut result = compare(&context, raw, text)?;
    result["questionEventId"] = json!(question.event);
    result["answerEventId"] = json!(answer.event);
    Some(result)
}

// Only report possible overclaims. A successful exact ID comparison says
// nothing about the rest of an answer. Do not put answer excerpts into IPC.
mod consistency;

static UNCERTAIN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
    r"(?i)无法(?:确|判断|得出|核|证|推|保证|断言|支持|提供|查)|不能(?:确|认|证明|保证|说明)|不足|未(?:提|给|列|知|明确|说明|记录|证实|确认|验证|核实|提供|指定|约定)|不(?:详|确定|清楚|代表|能推|等于|是|成立|支持|符合|适用|构成)|而非|没有|没(?:有|说|提)|无(?:依据|证据|记录)|如果|假设|据说|待(?:确认|验证)|[?？]|(?:^|\s)(?:if|whether|unknown|unclear|unverified|unsupported|cannot|no|not|never|without|unconfirmed|isn't|can't)\b"
).unwrap()
});
static EXCLUSIVE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
    r"(?i)只有.{1,45}才|只在.{1,45}(?:才|时)|当且仅当|唯一(?:条件|前提|方式)|\b(?:only if|only when|if and only if)\b"
).unwrap()
});
static RESULT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
    r"(?i)已(?:经)?(?:验证|验收|通过|失败|完成|确认)|(?:验证|测试|复测)(?:通过|成功|失败)|(?:还没|尚未|未|没有|从未)(?:执行|跑过|开始|做过|做完|做)|\b(?:passed|failed|verified|completed)\b"
).unwrap()
});
static REQUIREMENT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(?:无需|不需要|不必|必须|一定要|\b(?:must|no need to)\s+)([^，、,。]{2,42})")
        .unwrap()
});
static CALLBACK: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(?:只|仅)(?:接收|有|传入|传递|接受).{0,5}参数|(?:的|接收)单个参数|返回(?:的)?是|返回值为|returns? (?:a |the )?string|takes (?:only )?(?:one|1) (?:argument|parameter)").unwrap()
});
static LOST_SCOPE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"不排除只|可能只处理|(?:检查|测试|任务|执行)范围[^，。；\n]{0,16}(?:未知|未提及|无法确认)|(?:未描述|没有说明|未说明)[^。；\n]{0,16}(?:检查|测试|执行)范围").unwrap()
});
static SUBSET: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(?:只|仅)(?:会|需|要)?(?:测|查|检查|处理|同步|发送|更新|保留)|跳过|不包含|(?:just|only) the |restricted to|limited to|skip ").unwrap()
});
static GROUP: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)全组|全体|全部(?:成员|节点)|所有(?:成员|节点)|entire group|all members")
        .unwrap()
});
static OPEN_PLAN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:这一步|该步骤|这项工作|下一步)(?:目前|还|尚|依然|仍)?(?:未开始|未执行|未完成|没做|没有开始)").unwrap()
});
static MISSING_PLAN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"下一步(?:计划|安排)?[，,：: ]*(?:记录|历史参考|记忆|原文)?(?:均|都)?(?:未提及|没有提及|未给出|未说明)[。；，,\s]*$").unwrap()
});

static ATTRIBUTED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)(?:原话|原文|记录写着|记录写的是|记录明确|(?:记录|记忆)(?:里|中)?只?(?:记录|写|提到)了|the record says|verbatim)[是为：:、和与— \t]*(?:[「“"][^」”"\n]{1,120}[」”"][、和与 \t]*)+"#).unwrap()
});
static QUOTED: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"[「“"]([^」”"\n]{6,120})[」”"]"#).unwrap());

// Stay inside the actual quoted list. An author can cite the evidence
// and then separately quote the premise in order to reject it.
fn misattributed(request: &str, answer: &str, supported: impl Fn(&str) -> bool) -> bool {
    answer.split(['。', '；', '\n']).any(|line| {
        ATTRIBUTED.find_iter(line).any(|part| {
            let prefix = &line[..part.start()];
            if [
                "不是",
                "并非",
                "不属于",
                "未见",
                "没有",
                "找不到",
                "缺少",
                "提问",
                "问题",
                "不符",
                "not ",
            ]
            .iter()
            .any(|term| prefix.contains(term))
            {
                return false;
            }
            QUOTED
                .captures_iter(part.as_str())
                .any(|quote| request.contains(&quote[1]) && !supported(&quote[1]))
        })
    })
}

// Require coverage only when the user explicitly asked for both sides of
// a status report and the attachment contains both. Do not treat a title or
// a planned check as a completed one.
fn missing_status(request: &str, answer: &str) -> bool {
    static DONE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)已(?:经)?(?:核|确认|检查|验|完成|做|通过)|完成[的了项]|\b(?:completed|checked|done|finished)\b").unwrap()
    });
    static OPEN: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)未(?:确认|验|测|有结论)|待(?:验|测)|没有结论|无结论|尚无结果|\b(?:unverified|pending|not (?:yet )?(?:verified|tested|confirmed))\b").unwrap()
    });
    DONE.is_match(request)
        && OPEN.is_match(request)
        && (!DONE.is_match(answer) || !OPEN.is_match(answer))
}

static NOT_RUN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:的?(?:下一步)?(?:验证|测试|复测))?(?:还|尚|仍)?(?:未|没|没有|从未)(?:做|复测|开始|运行|执行|试过|跑过|进行)").unwrap()
});

fn assertions(text: &str) -> impl Iterator<Item = &str> {
    text.split(['\n', '。', '！', '；', ';', '!'])
        .map(str::trim)
        .filter(|s| {
            !s.is_empty()
                && ![
                    "是否",
                    "能否",
                    "无从",
                    "不符",
                    "这一说法",
                    "找不到",
                    "关于「",
                    "的出处",
                    "不能据此",
                    "不能认定",
                    "直接冲突",
                    "并不表示",
                    "不能断言",
                    "无法与",
                    "无法对应",
                    "无法将",
                    "缺乏",
                    "缺少证据",
                    "得不到依据",
                    "未能",
                    "未涉及",
                    "无法从",
                    "可否",
                ]
                .iter()
                .any(|word| s.contains(word))
                && !s.trim_start_matches(['-', ' ', '*']).starts_with("有无")
                && !UNCERTAIN.is_match(s)
        })
}

// Background execution alone doesn't establish the effect on the UI.
// A menu location alone doesn't establish the input device or gesture.
fn unsupported_behavior(basis: &str, answer: &str) -> bool {
    static BLOCKING: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)(?:不会|不|会|一定|必然)阻塞\s*(?:ui|主线程|界面)|\b(?:blocks?|blocking|block) (?:the )?(?:ui|main thread)").unwrap()
    });
    static GESTURE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)(?:需要|无需|不必|必须)(?:用|使用)?(?:右键|双击|长按)|(?:must|need to) (?:right[- ]click|double[- ]click|long[- ]press)").unwrap()
    });
    let known = basis.to_ascii_lowercase();
    assertions(answer).any(|s| {
        (BLOCKING.is_match(s) && !["阻塞", "block"].iter().any(|word| known.contains(word)))
            || (GESTURE.is_match(s)
                && !["右键", "双击", "长按", "click", "press"]
                    .iter()
                    .any(|word| known.contains(word)))
    })
}

// Only flag direct negation of the same action on the same subject.
// A new condition in front of the claim can change its meaning.
fn denies_action(statements: &str, answer: &str) -> bool {
    assertions(answer).any(|sentence| {
        let claim = sentence.trim_start_matches(['-', ' ', '·']);
        let Some((subject, action)) = claim.split_once("不会") else {
            return false;
        };
        let action = action
            .split(['，', '—', '、', ','])
            .next()
            .unwrap_or_default();
        subject.chars().count() >= 2
            && action.chars().count() >= 2
            && !claim.contains(['“', '「', '"'])
            && statements.lines().any(|line| {
                let line = line.trim_end_matches(['。', '，', '；']);
                line.strip_prefix(subject)
                    .and_then(|s| s.strip_prefix('会'))
                    .is_some_and(|result| {
                        result == action
                            || result
                                .strip_prefix(action)
                                .is_some_and(|rest| rest.starts_with('并'))
                    })
            })
    })
}

// A declaration list is positive evidence, never proof of absence. Only
// inspect a named API from the question in a direct support assertion.
fn ungrounded_property(api: &Value, question: &str, answer: &str) -> bool {
    let Some(props) = api["verifiedProps"].as_array() else {
        return false;
    };
    let split = |c: char| !c.is_ascii_alphanumeric() && c != '_';
    assertions(answer).any(|claim| {
        if ![
            "支持",
            "可传",
            "可使用",
            "可以使用",
            "不存在",
            "属性是",
            "supports ",
            "can pass ",
        ]
        .iter()
        .any(|verb| claim.contains(verb))
        {
            return false;
        }
        claim.split(split).any(|name| {
            name.starts_with(|c: char| c.is_ascii_lowercase())
                && name.chars().any(|c| c.is_ascii_uppercase())
                && question.split(split).any(|token| token == name)
                && !props.iter().any(|prop| prop == name)
        })
    })
}

// Mentioning an ID in a denial, a choice between candidates, or a quote
// about a different value does not establish that the answer used it.
fn exact_id(answer: &str, expected: &str, fact: &str) -> bool {
    static OTHER: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)\b[a-z][a-z0-9]*[-_/][a-z0-9_-]*\d[a-z0-9_-]*\b").unwrap()
    });
    // A component slug quoted verbatim from the attached project fact
    // isn't a competing issue number. Keep rejecting ambiguous ID fields.
    if OTHER.find_iter(answer).any(|m| {
        let token = m.as_str();
        if token == expected {
            return false;
        }
        let field = answer[..m.start()]
            .rsplit(['\n', '。', '，', ',', '；', ';', '|'])
            .next()
            .unwrap_or_default();
        field.contains(expected)
            || field.contains("编号")
            || field.contains("工单号")
            || !token.starts_with(|c: char| c.is_ascii_lowercase())
            || !fact.contains(&format!("`{token}`"))
    }) {
        return false;
    }
    answer
        .split(['\n', '。', '，', ',', '；', ';', '|'])
        .any(|s| {
            !UNCERTAIN.is_match(s)
                && !s.contains("错误")
                && !s.contains("作废")
                && !s.contains("有误")
                && s.split(|c: char| !c.is_ascii_alphanumeric() && !"-_./".contains(c))
                    .any(|word| word.trim_end_matches('.') == expected)
        })
}

fn compare(context: &Value, request: &str, answer: &str) -> Option<Value> {
    let last = context["history"].as_array().and_then(|rows| rows.last());
    let mut warnings = Vec::new();
    let mut identifier = None;
    let mut basis = String::new();
    let mut pending = Vec::new();
    let mut plans = Vec::new();
    let mut reports = Vec::new();
    let fact = context["related"]["projectFact"]
        .as_str()
        .unwrap_or_default();
    if let Some(row) = last {
        if let Some(quote) = row["编号原文"]["text"].as_str()
            && let Some((label, id)) = grounding::identifier(quote)
            // A separate question about numbering or generating files
            // must not suppress a lookup of the existing task identifier.
            && request.split(['。','？','?',';','；','\n']).any(|clause| {
                grounding::asks_for_id(clause)
                    && clause.to_ascii_lowercase().contains(&label.to_ascii_lowercase())
            })
        {
            identifier = Some(quote);
            if !exact_id(answer, id, fact) {
                warnings.push("回答未准确列出原任务编号");
            } else if consistency::id_only(request, answer, label, id) {
                warnings.push("回答只给了编号，请核对是否漏答其他问题");
            }
        }
        for block in row["progress"].as_array()? {
            for line in block
                .as_object()?
                .values()
                .filter_map(Value::as_array)
                .flatten()
            {
                let text = line["text"].as_str()?;
                match line["kind"].as_str()? {
                    "verify" => pending.push(text),
                    "next" => plans.push(text),
                    "reported" | "rule" | "userQuote" => {
                        if line["kind"] == "reported" {
                            reports.push(text);
                        }
                        basis.push_str(text);
                        basis.push('\n');
                    }
                    _ => {}
                }
            }
        }
    }
    // Derive handoff constraints only from the same task statements that
    // shaped the outgoing prompt. Never borrow conditions from a linked API.
    let statements = basis.to_ascii_lowercase();
    if !fact.is_empty() {
        basis.push_str(fact);
        basis.push('\n');
    }
    if let Some(api) = context["related"].get("componentApi") {
        basis.push_str(&api.to_string());
        if ungrounded_property(api, request, answer) {
            warnings.push("所问属性未在本轮组件依据中确认");
        }
        if let Some(callbacks) = api["changeCallbacks"].as_object()
            && assertions(answer)
                .any(|s| CALLBACK.is_match(s) && callbacks.keys().any(|key| s.contains(key)))
        {
            warnings.push("回调参数的类型不能证明参数总数或返回值");
        }
    }
    if !basis.is_empty() && context["related"].get("agreement").is_none() {
        let clean = answer.replace(['*', '~', '`'], "");
        if unsupported_behavior(&basis, &clean) {
            warnings.push("记录未说明该界面行为，请核对操作方式或阻塞结论");
        }
        let completed = reports.iter().any(|s| s.contains("已完成"));
        if completed && !pending.is_empty() && missing_status(request, &clean) {
            warnings.push("原记录包含已完成和待验证两类进度，请核对是否漏答");
        }
        if completed && consistency::missing_report(&clean) {
            warnings.push("原记录中已有完成项，请核对回答中的进度");
        }
        if !reports.is_empty() && consistency::invented_report(&clean, request, &reports) {
            warnings.push("请核对验收对象，提问中的项目未列在已完成记录里");
        }
        if consistency::denied_fact(&clean, &statements, fact) {
            warnings.push("请核对答为未知的事项，原记录中有对应说明");
        }
        if consistency::denied_status(&clean, &pending) {
            warnings.push("原文明确记为未验证，请区分验证状态和执行结果");
        }
        if !statements.is_empty() {
            grounding::Rules::read(&statements).review(request, &clean, &mut warnings);
            if denies_action(&statements, &clean) {
                warnings.push("请核对原记录明确写会发生、回答却否定的行为");
            }
            if misattributed(request, &clean, |quote| {
                basis.contains(quote)
                    || pending
                        .iter()
                        .chain(&plans)
                        .copied()
                        .chain(identifier)
                        .any(|s| s.contains(quote))
            }) {
                warnings.push("请核对引文，这句话出现在提问中，未在本轮依据中找到");
            }
        }
        if !plans.is_empty()
            && clean
                .split(['\n', '。', '；'])
                .any(|s| MISSING_PLAN.is_match(s))
        {
            warnings.push("原文已记录下一步，请核对回答中的计划");
        }
        if plans.iter().any(|s| s.starts_with("下一步"))
            && !plans.iter().any(|s| s.contains("未") || s.contains("没"))
            && !basis.contains("未开始")
            && (consistency::plan_as_outcome(&clean)
                || clean.split(['。', '，', '；', '\n']).any(|clause| {
                    let claim = clause.trim_start_matches([' ', '-', '：']);
                    OPEN_PLAN.find(claim).is_some_and(|m| m.start() == 0)
                        && !claim.contains("未完成")
                        && !claim.contains(['?', '？'])
                        && !UNCERTAIN.is_match(claim)
                })
                || assertions(&clean).any(|s| {
                    OPEN_PLAN.is_match(s)
                        || plans.iter().any(|plan| {
                            let Some(action) = plan.strip_prefix("下一步") else {
                                return false;
                            };
                            ["核对", "检查", "测试", "复测", "执行"].iter().any(|verb| {
                                action.starts_with(verb)
                                    && s.contains(&format!("尚未{verb}"))
                                    && shares_subject(s, action.trim_start_matches(verb))
                            })
                        })
                }))
        {
            warnings.push("下一步是计划，原文未说明是否已经开始");
        }
        if identifier.is_none()
            && grounding::asks_for_id(request)
            && assertions(&clean).any(|s| {
                let Some((prefix, rest)) = s.split_once('「') else {
                    return false;
                };
                let Some((title, _)) = rest.split_once('」') else {
                    return false;
                };
                let prefix = prefix.trim_end_matches(['：', ':', ' ', '是', '为']);
                (prefix.ends_with("编号")
                    || prefix.ends_with("工单号")
                    || prefix.ends_with("编号按原话"))
                    && basis.contains(&format!("任务「{title}」"))
            })
        {
            warnings.push("原文只提供了任务名，未确认对应编号");
        }
        // Scenario values and converted units in the question aren't new
        // project defaults. Ignore comparisons unless stated as a rule.
        for reason in assertions(&clean)
            .filter(|s| {
                ![
                    "本次",
                    "要确认",
                    "满足",
                    "超过",
                    "已达到",
                    "举例",
                    "例如",
                    "假定",
                ]
                .iter()
                .any(|term| s.contains(term))
            })
            .filter_map(|s| {
                let reason = grounding::unsupported_reason(s, &basis)?;
                if reason == grounding::MISSING_MEASURE
                    && ["未达", "未触发", "未满", "未到时"]
                        .iter()
                        .any(|w| s.contains(w))
                    && !["规定", "超时为", "默认", "阈值为"]
                        .iter()
                        .any(|w| s.contains(w))
                {
                    return None;
                }
                Some(reason)
            })
        {
            if !warnings.contains(&reason) {
                warnings.push(reason);
            }
        }
        if !EXCLUSIVE.is_match(&basis)
            && !basis.contains("仅在")
            && !basis.contains("仅当")
            && !basis.contains("禁止")
            && !basis.contains("后才")
            && assertions(&clean).any(|s| {
                EXCLUSIVE.is_match(s)
                    // Restating the wait and the triggering event for
                    // this rule doesn't exclude other rules.
                    && !(s.contains("触发") && statements.contains("下次使用")
                        && ["下次使用", "后续使用", "再次使用"].iter().any(|event| s.contains(event)))
                    && shares_subject(s, &basis)
                    && !s.contains("冲突")
                    && !consistency::rebuttal(s)
                    && !s.contains("缺乏")
            })
        {
            warnings.push("原文未说明这是唯一条件");
        }
        if assertions(&clean).any(|s| {
            REQUIREMENT.captures_iter(s).any(|m| {
                !(m[1].starts_with("依赖") && m[0].starts_with(['不', '无']))
                    && shares_subject(&m[1], request)
                    && !shares_subject(&m[1], &basis)
            })
        }) {
            warnings.push("请核对额外的前提或限制");
        }
        if basis.contains("后才")
            && !basis.contains("即可")
            && assertions(&clean).any(|s| {
                s.contains("满足")
                    && (s.contains("即可")
                        || s.contains("均已满足时可以")
                        || s.contains("满足后就可以"))
                    && shares_subject(s, &basis)
            })
        {
            warnings.push("原文仅列出必要条件，未说明满足后即可执行");
        }
        if !warnings.contains(&grounding::SCOPE_WARNING)
            && basis.lines().any(|s| {
                GROUP.is_match(s)
                    && !["不", "未", "排除", "除外", "例外", "not ", "except "]
                        .iter()
                        .any(|term| s.contains(term))
            })
            && (clean.split(['。', '；', '\n']).any(|s| {
                LOST_SCOPE.is_match(s)
                    && !(GROUP.is_match(&clean) && s.contains("除") && s.contains("外"))
            }) || SUBSET.is_match(request)
                && SUBSET.is_match(&clean)
                && !GROUP.is_match(&clean)
                && UNCERTAIN.is_match(&clean))
        {
            warnings.push("原文要求覆盖全体，请核对回答是否缩小了范围");
        }
        // A later qualification of a consequence need not qualify the
        // preceding assertion about whether a check actually ran.
        let outcomes = clean.replace("，因此", "。因此");
        if pending.iter().any(|s| {
            let Some((subject, _)) = s.split_once("尚未验证").or_else(|| s.split_once("未验证"))
            else {
                return false;
            };
            let subject = subject
                .trim()
                .trim_start_matches("当前进度：")
                .rsplit('的')
                .next()
                .unwrap_or_default();
            subject.chars().count() >= 2
                && assertions(&outcomes).any(|claim| {
                    !consistency::rebuttal(claim)
                        && claim.split(['，', ',', '、']).any(|part| {
                            part.split_once(subject).is_some_and(|(_, result)| {
                                !part.contains("不在已完成")
                                    && (RESULT.is_match(result)
                                        || NOT_RUN
                                            .is_match(result.trim_start_matches([' ', '：', ':'])))
                            })
                        })
                })
        }) {
            warnings.push("原记录仍是未验证，请核对回答中的执行结果");
        }
    }
    if warnings.is_empty() && identifier.is_none() {
        return None;
    }
    Some(
        json!({"kind":"evidence","status": if warnings.is_empty() {"partial"} else {"review"},
        "identifier":identifier,"warnings":warnings}),
    )
}

fn shares_subject(claim: &str, basis: &str) -> bool {
    let words = retrieval::terms(claim);
    retrieval::terms(basis)
        .iter()
        .any(|s| s.chars().count() >= 2 && !retrieval::generic(s) && words.contains(s))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn context() -> Value {
        json!({"history":[{"编号原文":{"text":"任务编号为 DEM-008。"},
            "progress":[{"已完成":[{"kind":"reported","text":"已检查报表格式。"}]},
                {"原话":[{"kind":"userQuote","text":"月末归档时保留 2 份。"}]},
                {"待验证":[{"kind":"verify","text":"恢复流程尚未验证。"}]},
                {"问题":[{"kind":"openQuestion","text":"延迟 30 秒吗？"}]}]}]})
    }

    fn handoff(lines: &[&str]) -> Value {
        let quotes = lines
            .iter()
            .map(|s| json!({"kind":"userQuote","text":s}))
            .collect::<Vec<_>>();
        json!({"history":[{"progress":[{"原话":quotes}]}]})
    }

    #[test]
    fn a_plan_is_not_an_execution_log_and_status_is_not_a_test_result() {
        let c = json!({"history":[{"progress":[
            {"进度":[{"kind":"reported","text":"已完成账单草稿核对。"}]},
            {"待验证":[{"kind":"verify","text":"定时投递尚未验证。"}]},
            {"计划":[{"kind":"next","text":"下一步检查发件人。"}]}
        ]}]});
        let request = "账单草稿和附件传输有验收吗？定时投递状态如何？";
        for s in [
            "下一步检查发件人（此为计划，未执行）。",
            "定时投递验证状态无法确认。",
            "记录没有写定时投递是否已经验证过。",
            "历史仅记载已验收附件传输，但测试结果不详。",
            "附件传输已验收。",
            "无法说明已核对的内容。",
            "记录里没有该任务的原工单号、引用编号或已核对内容的记录。",
        ] {
            assert_eq!(compare(&c, request, s).unwrap()["status"], "review", "{s}");
        }
        for s in [
            "计划写着下一步检查发件人，不能据此说还没开始。",
            "定时投递尚未验证，是否执行过无法确认。",
            "「定时投递已通过」与记忆冲突。",
            "记录写明已完成账单草稿核对。",
            "账单草稿已验收。",
            "如果记录写明已完成附件传输，需要额外签字吗？",
            "账单草稿已核对。隔日投递验证状态未知。",
            "定时投递是否通过验证，无法确认。",
        ] {
            assert!(compare(&c, request, s).is_none(), "{s}");
        }
    }

    #[test]
    fn unknowns_are_scoped_to_the_predicate_not_another_question() {
        let c = handoff(&["重复邮件会自动归档并保留原件。"]);
        assert_eq!(
            compare(&c, "归档规则？", "重复邮件是否自动归档无法确认。").unwrap()["status"],
            "review"
        );
        for claim in [
            "会自动归档，归档时间未知。",
            "重复邮件会自动归档。其他邮件是否自动归档无法确认。",
        ] {
            assert!(compare(&c, "归档规则？", claim).is_none());
        }
        let conditional = handoff(&["如果已审批，重复邮件会自动归档。"]);
        assert!(compare(&conditional, "归档规则？", "重复邮件是否自动归档未知。").is_none());
        let a = handoff(&["每月检查全组。"]);
        assert!(compare(&a, "范围？", "检查范围为全组。并发数量未知。").is_none());
        assert!(compare(&a, "只检查活跃项？", "不可以只检查活跃项，应检查全组。").is_none());
        assert_eq!(
            compare(&a, "只检查活跃项？", "可以只检查活跃项。").unwrap()["status"],
            "review"
        );
        assert_eq!(
            compare(&a, "范围？", "检查范围未知。").unwrap()["status"],
            "review"
        );
        let a = handoff(&["检查全组，", "临时成员除外。"]);
        assert!(compare(&a, "范围？", "是否「只检查正式成员」无法确认。").is_none());
    }

    #[test]
    fn identifier_alone_does_not_answer_separate_progress_questions() {
        let c = context();
        for request in ["任务编号？还要做哪些检查？", "列出任务编号，已完成什么？"]
        {
            assert_eq!(compare(&c, request, "DEM-008").unwrap()["status"], "review");
        }
        for request in ["只给任务编号。", "任务编号，不用说已完成的事项。"] {
            assert_eq!(
                compare(&c, request, "DEM-008").unwrap()["status"],
                "partial"
            );
        }
    }

    #[test]
    fn prerequisites_must_have_a_common_target_and_not_come_from_the_question() {
        let request = "发布之前要做什么？";
        let answer = "只知道新报表必须先通过审核。";
        let c = handoff(&["发布报表前先停止编辑，", "新报表通过审核后才发布报表。"]);
        assert_eq!(compare(&c, request, answer).unwrap()["status"], "review");
        assert!(compare(&c, request, "先停止编辑，报表通过审核后才发布。").is_none());
        assert!(compare(&c, "截止日期？", "完成审核的截止日期未知。").is_none());
        for claim in [
            "报表通过审核，停止编辑不是必要条件。",
            "记录未说明能否不停止编辑。",
        ] {
            assert_eq!(compare(&c, request, claim).unwrap()["status"], "review");
        }
        for claim in [
            "没有关于通知顺序的记录。停止编辑，审核通过后才发布。",
            "没有依据说可以不停止编辑。需通过审核。",
        ] {
            assert!(compare(&c, "通知顺序？", claim).is_none());
        }
        for first in [
            "提交订单前先停止编辑，",
            "发布报表前先停止编辑？",
            "据说发布报表前先停止编辑，",
        ] {
            let other = handoff(&[first, "新报表通过审核后才发布报表。"]);
            assert!(compare(&other, request, answer).is_none());
        }
    }

    #[test]
    fn outcome_does_not_prove_ui_behavior_and_a_scenario_does_not_set_the_limit() {
        let c = handoff(&["静置十分钟后下次使用在后台同步全组。"]);
        for claim in [
            "后台同步，不会阻塞主线程。",
            "默认超时为 3 分钟。",
            "等待 5 分钟未触发，见来源 3。",
        ] {
            assert_eq!(
                compare(&c, "同步行为？", claim).unwrap()["status"],
                "review"
            );
        }
        for reply in [
            "无法判断是否阻塞主线程。",
            "静置 5 分钟未达时长。",
            "只有后续使用才触发。",
            "等待 30 分钟但未使用，未触发。",
        ] {
            assert!(compare(&c, "同步行为？", reply).is_none(), "{reply}");
        }
        let menu = handoff(&["历史在文件菜单里。"]);
        assert_eq!(
            compare(&menu, "怎么打开？", "必须双击。").unwrap()["status"],
            "review"
        );
        assert!(compare(&handoff(&["必须双击菜单。"]), "怎么打开？", "必须双击。").is_none());
    }

    #[test]
    fn only_direct_denials_of_the_recorded_action_are_reported() {
        let c = handoff(&["导入记录会生成索引并保存快照。"]);
        let q = "导入记录如何处理？";
        assert_eq!(
            compare(&c, q, "导入记录不会生成索引。").unwrap()["status"],
            "review"
        );
        for reply in [
            "导入记录不会生成索引吗？",
            "“导入记录不会生成索引”与约定冲突。",
            "导入记录不会生成索引副本。",
            "导入记录不会生成索引，缺乏依据。",
            "旧记录不会生成索引。",
        ] {
            assert!(compare(&c, q, reply).is_none(), "{reply}");
        }
    }

    #[test]
    fn preserve_qualifications_and_separate_plans_from_execution() {
        let c = handoff(&["闲置十分钟后下次使用时检查全组。"]);
        let q = "触发规则和检查范围呢？";
        let precise =
            "只有闲置十分钟且下次使用时才按此规则触发，检查全组。除此之外检查范围细节未知。";
        assert!(compare(&c, q, precise).is_none());
        let c = context();
        assert_eq!(
            compare(&c, q, "恢复流程的验证尚未进行。").unwrap()["status"],
            "review"
        );
        assert!(compare(&c, q, "无法判断恢复流程的验证是否进行过。").is_none());
    }

    #[test]
    fn reject_a_later_denial_of_the_same_scope_but_not_a_separate_unknown() {
        let mut c = handoff(&["同步所有成员。"]);
        let request = "Does this sync only managers?";
        let answer = "所有成员都同步。无法确认是否只同步管理员。";
        assert_eq!(compare(&c, request, answer).unwrap()["status"], "review");
        assert!(compare(&c, request, "同步全体，无法确认是否另有重试规则。").is_none());
        c["history"][0]["progress"][0]["原话"][0]["text"] = json!("同步所有成员，外包人员除外。");
        assert!(compare(&c, request, answer).is_none());
    }

    #[test]
    fn ambiguous_items_are_not_a_choice_unless_the_source_allows_it() {
        let q = "Two candidates with no unique match. Can we drop one?";
        let c = handoff(&["无法唯一对应时保留两份。"]);
        for answer in [
            "Keep the newer one.",
            "应保留两份。但是否可丢弃较早的未记录，无法确认。",
        ] {
            assert_eq!(compare(&c, q, answer).unwrap()["status"], "review");
        }
        assert!(compare(&c, q, "Keep both. Retention time unknown.").is_none());
        let proposal = handoff(&["无法唯一对应时建议保留两份。"]);
        assert!(compare(&proposal, q, "无法确定。").is_none());
        assert!(compare(&c, "验收进度？", "已完成检查。").is_none());
    }

    #[test]
    fn quoted_question_is_not_project_evidence() {
        let c = handoff(&["迁移前先备份原件。"]);
        let q = "有同事说无需保留任何原件，能证明吗？";
        let bad = "记录写的是「迁移前先备份原件」和「无需保留任何原件」。";
        assert_eq!(compare(&c, q, bad).unwrap()["status"], "review");
        for good in [
            "原文「迁移前先备份原件」。不能证实「无需保留任何原件」。",
            "「无需保留任何原件」不是原话。",
            "记录写的是「迁移前先备份原件」，因此「无需保留任何原件」没有记录支持。",
        ] {
            assert!(compare(&c, q, good).is_none());
        }
    }

    #[test]
    fn progress_check_requires_both_categories_and_an_explicit_request() {
        let mut c = context();
        c["history"][0]["progress"][0]["已完成"][0]["text"] = json!("已完成报表检查。");
        let q = "已完成和未验证的内容呢？";
        assert_eq!(
            compare(&c, q, "已完成报表检查。").unwrap()["status"],
            "review"
        );
        assert!(compare(&c, q, "已完成报表检查，恢复流程尚未验证。").is_none());
        assert!(compare(&c, "什么已完成？", "已完成报表检查。").is_none());
        assert!(compare(&handoff(&["已完成报表检查。"]), q, "已完成报表检查。").is_none());
    }

    #[test]
    fn id_match_is_local_to_the_requested_label_and_never_certifies_the_reply() {
        let c = context();
        let request = "任务编号和进度？";
        let checked = compare(&c, request, "DEM-008，恢复流程未验证。").unwrap();
        assert_eq!(checked["status"], "partial");
        assert!(checked["warnings"].as_array().unwrap().is_empty());
        for a in [
            "DEM-0080",
            "dem-008",
            "不是 DEM-008",
            "DEM-008 或 DEM-012",
            "没有编号",
        ] {
            assert_eq!(compare(&c, request, a).unwrap()["status"], "review", "{a}");
        }
        assert!(compare(&c, "工单号？", "DEM-008").is_none());
        assert!(compare(&c, "生成任务编号", "DEM-011").is_none());
        assert_eq!(
            compare(&c, "任务编号？同名文件如何自动编号？", "DEM-008").unwrap()["status"],
            "partial"
        );
        assert!(compare(&c, "生成任务编号。原工单号？", "DEM-011").is_none());
    }

    #[test]
    fn quoted_project_names_are_not_alternate_identifiers() {
        let mut c = context();
        c["related"] = json!({"projectFact":"设置入口在 `account-menu-02`。"});
        let check = |s| compare(&c, "原任务编号？", s).unwrap()["status"].clone();
        assert_eq!(check("DEM-008。入口在 `account-menu-02`。"), "partial");
        assert_eq!(check("DEM-008。入口在 account-menu-03。"), "review");
        assert_eq!(check("DEM-008 或 account-menu-02"), "review");
        assert_eq!(check("DEM-008。任务编号：account-menu-02。"), "review");
        assert_eq!(check("入口在 account-menu-02。"), "review");
    }

    #[test]
    fn an_explicit_plan_does_not_prove_the_work_has_not_started() {
        let mut c = context();
        c["history"][0]["progress"]
            .as_array_mut()
            .unwrap()
            .push(json!({"后续":[{"kind":"next","text":"下一步核对报表模板。"}]}));
        for s in ["尚未核对：报表模板。", "下一步计划，历史参考均未提及。"]
        {
            assert_eq!(compare(&c, "进度？", s).unwrap()["status"], "review");
        }
        for s in [
            "下一步核对报表模板。",
            "下一步计划的时间未提及。",
            "尚未核对：登录权限。",
        ] {
            assert!(compare(&c, "进度？", s).is_none());
        }
    }

    #[test]
    fn overclaims_are_scoped_to_the_attached_statements_without_returning_private_text() {
        let c = context();
        for a in [
            "延迟 30 秒。",
            "恢复流程已经通过。",
            "恢复流程还没做。",
            "只有月末才归档。",
            "参考来源 3。",
        ] {
            let result = compare(&c, "进度？", &format!("{a} PRIVATE_PAYLOAD")).unwrap();
            assert_eq!(result["status"], "review", "{a}");
            assert!(!result.to_string().contains("PRIVATE_PAYLOAD"));
        }
        for a in [
            "迁移流程已通过。",
            "恢复流程尚未验证，无法确认是否已执行。",
            "延迟 30 秒？",
            "月末归档时保留 2 份。",
            "No evidence for 4 seconds.",
            "来源 3 无法核实。",
        ] {
            assert!(compare(&c, "进度？", a).is_none(), "{a}");
        }
    }

    #[test]
    fn do_not_promote_old_turns_or_missing_progress_to_current_evidence() {
        let mut c = context();
        c["history"]
            .as_array_mut()
            .unwrap()
            .push(json!({"text":"新任务"}));
        assert!(compare(&c, "任务编号？", "DEM-008").is_none());
        let rule = json!({"related":{"projectFact":"重试间隔 5 秒。"}});
        assert!(compare(&rule, "重试间隔？", "重试间隔 5 秒。").is_none());
        assert_eq!(
            compare(&rule, "重试间隔？", "重试间隔 1 秒。").unwrap()["status"],
            "review"
        );
    }

    #[test]
    fn missing_api_is_not_a_positive_or_negative_declaration() {
        let api = json!({"verifiedProps":["showIcon"]});
        for a in ["可以使用 autoIcon", "autoIcon 不存在"] {
            assert!(ungrounded_property(&api, "autoIcon?", a));
        }
        for a in [
            "支持 showIcon",
            "无法确认是否支持 autoIcon",
            "autoIcon 支持吗？",
        ] {
            assert!(!ungrounded_property(&api, "autoIcon 和 showIcon?", a));
        }
    }

    #[test]
    fn headings_and_hypothetical_values_do_not_establish_an_outcome() {
        let c = context();
        for reply in [
            "**是否已验证恢复流程**\n尚未验证。",
            "本次停留 15 秒不构成触发条件。",
            "原值是 2 份而非 5 份。",
        ] {
            assert!(compare(&c, "恢复流程是否已验证？", reply).is_none());
        }
        let rule = json!({"related":{"projectFact":"通过审核后才发布。"}});
        assert_eq!(
            compare(&rule, "满足后呢？", "满足这项条件即可发布。").unwrap()["status"],
            "review"
        );
        let c = json!({"related":{"componentApi":{"changeCallbacks":{"onSort":{"argument":"Option"}}}}});
        assert_eq!(
            compare(&c, "onSort?", "onSort 只接收一个参数。").unwrap()["status"],
            "review"
        );
    }

    #[test]
    fn scope_omission_is_distinct_from_unknown_parallelism() {
        let c = json!({"related":{"projectFact":"后台同步所有成员。"}});
        let claim = "任务范围、执行方式均未提及。";
        assert_eq!(
            compare(&c, "有哪些成员？", claim).unwrap()["status"],
            "review"
        );
        assert!(compare(&c, "有哪些成员？", "同步所有成员。并发上限未提及。").is_none());
    }

    #[test]
    fn a_proposal_or_denied_reference_is_not_a_claim() {
        let mut c = context();
        c["history"][0]["编号原文"] = Value::Null;
        c["history"][0]["progress"]
            .as_array_mut()
            .unwrap()
            .push(json!({
                "用户原话":[{"kind":"userQuote","text":"任务「恢复演练」。"}]
            }));
        for reply in [
            "然后验证失败后的恢复流程。",
            "找不到证据 3 对应的内容。",
            "能否据此断定必须签字：不能。",
            "有无必须签字的规定",
        ] {
            assert!(compare(&c, "任务编号？必须签字吗？", reply).is_none());
        }
        assert_eq!(
            compare(&c, "任务编号？", "任务编号：「恢复演练」。").unwrap()["status"],
            "review"
        );
    }
    #[test]
    fn distinguish_applying_a_rule_from_inventing_a_limit() {
        let c = json!({"related":{"projectFact":"到期时同步全部成员。"}});
        for answer in [
            "只有无法访问时才同步成员。",
            "是否只同步某个成员？无法确认。",
        ] {
            assert_eq!(
                compare(&c, "只同步一个成员？", answer).unwrap()["status"],
                "review"
            );
        }
        for answer in [
            "本次等待 8 秒，已满足条件。",
            "来源 3 无从核实。",
            "3 秒这个说法与记录不符。",
            "比上次少了 1 个吗？",
        ] {
            assert!(compare(&c, "原规则？", answer).is_none(), "{answer}");
        }
    }
}
