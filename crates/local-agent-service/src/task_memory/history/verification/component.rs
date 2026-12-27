//! Derive a bounded description of an API from current, already cited files.
//! No source lines or runtime values are persisted or sent to the agent.
use super::*;
use std::collections::{BTreeMap, BTreeSet};

fn identifier(word: &str) -> bool {
    word.len() <= 48
        && word.starts_with(|c: char| c.is_ascii_lowercase())
        && word.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        && evidence::line(&format!("property {word}")).is_some()
        && !["token", "key", "secret", "password", "credential", "auth"]
            .iter()
            .any(|s| word.to_ascii_lowercase().contains(s))
}

fn mentions(text: &str, name: &str) -> bool {
    text.split(|c: char| !c.is_ascii_alphanumeric() && !matches!(c, '_' | '-'))
        .any(|v| v == name)
}

// A paraphrase can invent a mode or property even if its source files are
// current. Only suppress an unsupported visibility clause when the cited
// implementation proves the guard independently. Never broadcast the source
// code or promote the guard of an unrelated component.
fn without_unknown_guard(text: &str, api: &Value, evidence: &str) -> String {
    let Some(option) = api.get("controlledOption") else {
        return text.to_owned();
    };
    let Some(guard) = option["condition"].as_str() else {
        return text.to_owned();
    };
    let mut out = String::new();
    for sentence in text.split_inclusive(['。', '；', ';', '\n']) {
        for clause in sentence.split_inclusive(['，', ',']) {
            let s = clause.trim();
            let unknown = s
                .strip_prefix("仅在")
                .or_else(|| s.strip_prefix("只有"))
                .and_then(|v| v.split_once(['时', '才']))
                .is_some_and(|(condition, effect)| {
                    ["显示", "渲染", "出现", "启用"]
                        .iter()
                        .any(|v| effect.contains(v))
                        && !effect.contains(['不', '勿', '禁'])
                        && condition
                            .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                            .any(|word| {
                                identifier(word)
                                    && !mentions(evidence, word)
                                    && !mentions(guard, word)
                            })
                });
            if unknown {
                if out.ends_with(['，', ',']) {
                    out.pop();
                    out.push('。');
                }
                // A dependent tail must not become unconditional.
                break;
            }
            out.push_str(clause);
        }
    }
    if out.trim().is_empty() {
        guard.to_owned()
    } else {
        out
    }
}

// Only flat fields from the owner's own declaration. In particular, a field
// on a nested object, JSX child, example, or another FooProps is not a prop.
// Union arms can add names, never imply the names may be used together.
fn declared<'a>(code: &'a str, owner: &str) -> Option<BTreeMap<&'a str, &'a str>> {
    let mut fields = BTreeMap::new();
    let mut base = false;
    for suffix in ["Props", "BaseProps"] {
        if suffix == "BaseProps" && !base {
            break;
        }
        let name = format!("{owner}{suffix}");
        let mut matches = code.lines().enumerate().filter(|(_, line)| {
            let s = line.strip_prefix("export ").unwrap_or(line);
            ["interface ", "type "].iter().any(|p| {
                s.strip_prefix(p)
                    .and_then(|t| t.strip_prefix(&name))
                    .is_some_and(|v| v.starts_with([' ', '=', '{']))
            })
        });
        let (line, header) = matches.next()?;
        if matches.next().is_some() {
            return None;
        }
        if suffix == "Props" {
            base = mentions(header, &format!("{owner}BaseProps"));
        }
        let mut depth = 0_i32;
        let mut comment = false;
        for (i, raw) in code.lines().skip(line).take(120).enumerate() {
            if i > 0
                && !raw.starts_with(char::is_whitespace)
                && !raw.trim().is_empty()
                && !raw.starts_with(['}', ')', '|', '&'])
            {
                break;
            }
            let s = raw.trim();
            if comment || s.starts_with("/*") {
                comment = !s.contains("*/");
                continue;
            }
            let s = s.split_once("//").map_or(s, |v| v.0).trim_end();
            if s.contains("/*") || s.contains('`') {
                return None;
            }
            if depth == 1
                && let Some((key, ty)) = s.split_once(':')
            {
                let key = key
                    .trim()
                    .trim_end_matches('?')
                    .trim_start_matches("readonly ");
                let ty = ty.trim().trim_end_matches([';', ',']);
                if identifier(key) && !ty.is_empty() && ty != "never" {
                    fields
                        .entry(key)
                        .and_modify(|v| {
                            if *v != ty {
                                *v = ""
                            }
                        })
                        .or_insert(ty);
                }
            }
            depth += s.matches('{').count() as i32 - s.matches('}').count() as i32;
            if !(0..=8).contains(&depth) {
                return None;
            }
            if depth == 0 && (s.ends_with(';') || raw == "}") {
                break;
            }
        }
        if depth != 0 || comment {
            return None;
        }
    }
    (!fields.is_empty()).then_some(fields)
}

fn owner(code: &str, path: &str) -> Option<String> {
    let stem = normalize(Path::new(path).file_stem()?.to_str()?);
    let mut names = code.lines().filter_map(|raw| {
        let line = raw.strip_prefix("export ").unwrap_or(raw);
        let name = line
            .strip_prefix("interface ")
            .or_else(|| line.strip_prefix("type "))?
            .split([' ', '{', '='])
            .next()?
            .strip_suffix("Props")?;
        (name.len() <= 48
            && name.starts_with(|c: char| c.is_ascii_uppercase())
            && name.bytes().all(|b| b.is_ascii_alphanumeric())
            && normalize(name) == stem)
            .then_some(name)
    });
    let first = names.next()?;
    names.next().is_none().then(|| first.to_owned())
}

// A block may be cited as e.g. "account-menu-01" while its implementation
// declares AccountMenuProps. Match a whole identifier and its actual directory.
fn names_owner(path: &str, name: &str, text: &str) -> bool {
    let parent = Path::new(path)
        .parent()
        .and_then(Path::file_name)
        .and_then(|s| s.to_str());
    text.split(|c: char| !c.is_ascii_alphanumeric() && !matches!(c, '-' | '_'))
        .filter(|id| !id.is_empty())
        .any(|id| {
            id == name
                || (Some(id) == parent
                    && id.rsplit_once('-').is_some_and(|(stem, n)| {
                        !n.is_empty()
                            && n.bytes().all(|b| b.is_ascii_digit())
                            && normalize(stem) == normalize(name)
                    }))
        })
}

// Retain only short literal unions directly linked to this field. Each
// value must independently occur in a scoped citation, not just the summary.
fn choices<'a>(code: &'a str, cited: &str, alias: &str) -> Option<BTreeSet<&'a str>> {
    let prefix = format!("export type {alias} =");
    let mut declarations = code
        .match_indices(&prefix)
        .filter(|(i, _)| *i == 0 || code.as_bytes()[*i - 1] == b'\n');
    let i = declarations.next()?.0 + prefix.len();
    let (literals, _) = code[i..].split_once(';')?;
    if declarations.next().is_some() || literals.len() > 256 {
        return None;
    }
    let choices = literals
        .trim()
        .strip_prefix('|')
        .unwrap_or(literals)
        .split('|')
        .map(|s| {
            let value = s.trim().strip_prefix('"')?.strip_suffix('"')?;
            (value.len() <= 20
                && identifier(value)
                && value.bytes().all(|b| b.is_ascii_lowercase())
                && (cited.contains(&format!("\"{value}\""))
                    || cited.contains(&format!("`{value}`"))))
            .then_some(value)
        })
        .collect::<Option<BTreeSet<_>>>()?;
    (2..=8).contains(&choices.len()).then_some(choices)
}

fn add_choices(
    api: &mut Value,
    code: &str,
    cited: &str,
    owner: &str,
    props: &BTreeMap<&str, &str>,
    guides: &[&str],
) {
    for (field, ty) in props {
        let capitalized = format!("{}{}", field[..1].to_ascii_uppercase(), &field[1..]);
        let alias = format!("{owner}{capitalized}");
        if *ty != alias {
            continue;
        }
        let Some(options) = choices(code, cited, &alias) else {
            continue;
        };
        api["choicesByProp"][*field] = json!(options);
        let change = format!("on{capitalized}Change");
        // A similarly named function can be a notification with no payload,
        // or take an unrelated event. Require the actual value type.
        if !props.get(change.as_str()).is_some_and(|s| {
            s.strip_prefix('(')
                .and_then(|s| s.split_once(") =>"))
                .and_then(|(arg, _)| arg.split_once(':'))
                .is_some_and(|(param, ty)| identifier(param) && ty.trim() == alias)
        }) {
            continue;
        }
        // A typed callback proves its parameter, not a visibility guard,
        // a default selection, or any particular persistence mechanism.
        // A cross-component guide may name a pair without owning the
        // component. Only the checked declaration supplies the argument.
        // Never treat these guides as code, additional options or a guard.
        if mentions(cited, &change)
            || guides
                .iter()
                .any(|line| mentions(line, field) && mentions(line, &change))
        {
            api["changeCallbacks"][&change] = json!({
                "valueProp": field,
                "argument": alias,
                "role": "该属性是回调函数。函数参数是从可选字符串中选出的新值。更新及保存由调用方决定。"
            });
        }
        if cited.contains(&format!("if ({field} && {change})"))
            && code.lines().any(|s| {
                s.trim_start()
                    .starts_with(&format!("if ({field} && {change})"))
            })
        {
            api["controlledOption"] = json!({
                "valueProp":field,
                "onChangeProp":change,
                "condition":format!("同时提供当前值 {field} 和变更回调 {change} 时启用。")
            });
        }
    }
}

// Only the complete two-arm discriminated union proves that the same prop
// is forbidden on one arm and mandatory on the other. A third arm, nested
// type or optional second value must not silently change the conclusion.
fn combination(
    code: &str,
    name: &str,
    evidence: &str,
    props: &BTreeMap<&str, &str>,
) -> Option<String> {
    let head = format!("type {name}Props = ");
    let start = code
        .lines()
        .find_map(|s| s.strip_prefix("export ").unwrap_or(s).strip_prefix(&head))?;
    let (_, rest) = code.split_once(&format!("{head}{start}"))?;
    let (tail, _) = rest.split_once(");")?;
    if tail.len() > 1024 {
        return None;
    }
    let union = format!("{start}{tail}")
        .split_whitespace()
        .collect::<String>();
    let body = union.strip_prefix(&format!("{name}BaseProps&("))?;
    let (left, right) = body
        .strip_prefix('|')
        .unwrap_or(body)
        .strip_prefix('{')?
        .strip_suffix('}')?
        .split_once("}|{")?;
    let (key, arm) = left.split_once("?:\"")?;
    let (off, never) = arm.split_once("\";")?;
    let dependent = never.strip_suffix("?:never;")?;
    let (on, ty) = right
        .strip_prefix(&format!("{key}:\""))?
        .split_once(&format!("\";{dependent}:"))?;
    if !props.contains_key(key)
        || props.get(dependent)?.is_empty()
        || *props.get(dependent)? != ty.strip_suffix(';')?
        || ![off, on]
            .iter()
            .all(|v| identifier(v) && mentions(evidence, v))
        || off == on
    {
        return None;
    }
    Some(format!(
        "未传 {key} 或 {key}=\"{off}\" 时禁止传 {dependent}。{key}=\"{on}\" 时必须传 {dependent}。"
    ))
}

// Distinguish a stored preference from a derived value. All alternatives
// must belong to the same verified property and the same guide sentence.
fn preference(api: &Value, guide: &str) -> Option<String> {
    let key = api["controlledOption"]["valueProp"].as_str()?;
    let handler = api["controlledOption"]["onChangeProp"].as_str()?;
    if !mentions(guide, key) || !mentions(guide, handler) {
        return None;
    }
    let values = api["choicesByProp"][key].as_array()?;
    for sentence in guide.split(['。', '；']) {
        let Some((left, right)) = sentence.split_once("避免") else {
            continue;
        };
        if !left.trim_start().starts_with("保留")
            || !left.contains("偏好")
            || !right.contains("解析")
        {
            continue;
        }
        let mut saved = None;
        for word in values {
            let value = word.as_str()?;
            if mentions(left, value) {
                if saved.replace(value).is_some() {
                    return None;
                }
            } else if !mentions(right, value) {
                return None;
            }
        }
        let value = saved?;
        return Some(format!(
            "保留用户保存的 {key}={value} 偏好。不得用本次解析出的显示值覆盖该偏好。"
        ));
    }
    None
}

fn icon_placement(guide: &str, name: &str, fields: &BTreeMap<&str, &str>) -> bool {
    if fields.keys().any(|field| {
        let key = field.to_ascii_lowercase();
        key.contains("icon") || key.contains("glyph")
    }) || !guide.contains("显式传入")
    {
        return false;
    }
    let content = format!("将图标放在`{name}Content`前");
    guide.split(['。', '；']).any(|sentence| {
        let s = sentence.split_whitespace().collect::<String>();
        (s.starts_with("将图标放在正文前") || s.starts_with(&content))
            && !s.contains(['不', '禁', '勿'])
    })
}

fn optional_icon(code: &str, guide: &str, cited: &str) -> bool {
    if !mentions(cited, "children")
        || !code.contains("{children}")
        || !guide.contains("调用方显式传入")
        || !guide.contains("图标或")
        || ["必须", "必填", "必选", "始终显示"]
            .iter()
            .any(|s| guide.contains(s))
    {
        return false;
    }
    let mut documented = false;
    for line in code.lines() {
        let s = line.trim_start().to_ascii_lowercase();
        if s.starts_with('*') {
            documented |= mentions(&s, "icon") && mentions(&s, "child");
        } else if s.contains("icon") || s.contains("<svg") || s.contains("glyph") {
            return false;
        }
    }
    documented
}

// A ReactNode field alone says nothing about its default. Require both
// explicit guide wording and the owning component's empty render branch.
fn omitted_badge(code: &str, guide: &str, owner: &str) -> bool {
    if !guide.split(['。', '；']).any(|part| {
        matches!(
            part.trim(),
            "前置图标或 Badge 由调用方显式传入" | "Badge 由调用方显式传入"
        )
    }) {
        return false;
    }
    let Some((_, body)) = code.split_once(&format!("const {owner} = forwardRef<")) else {
        return false;
    };
    let Some((body, _)) = body.split_once("\n);") else {
        return false;
    };
    let Some((args, body)) = body.split_once("}, ref) => {") else {
        return false;
    };
    let Some((_, args)) = args.split_once("({") else {
        return false;
    };
    let body = body.split_whitespace().collect::<Vec<_>>().join(" ");
    if !args.split(',').any(|v| v.trim() == "badge")
        || !args.split(',').any(|v| v.trim() == "children")
        || body.contains("/*")
        || body.contains("//")
        || body.contains('`')
    {
        return false;
    }
    let Some((setup, render)) = body.split_once("return (") else {
        return false;
    };
    setup.split(';').any(|statement| {
        let Some((variable, expr)) = statement
            .trim()
            .strip_prefix("const ")
            .and_then(|s| s.split_once(" = "))
        else {
            return false;
        };
        let Some((condition, value)) = expr.split_once(" ? null : ") else {
            return false;
        };
        identifier(variable)
            && condition.split(" || ").next() == Some("badge == null")
            && !condition.contains(['?', ':', '&'])
            && value.contains("<Badge")
            && value.contains("{badge}")
            && body.matches("<Badge").count() == 1
            && render.contains(&format!("{{{variable}}} {{children}}"))
    })
}

// The cited introduction often splits appearance and composition into two
// paragraphs. Only recognize a directly adjacent composition instruction
// tied to this implementation by the guide's own metadata. Never copy the
// paragraph into a finding or send neighbouring prose to the model.
fn adjacent_composition(root: &Path, seed: &Reference, path: &str, owner: &str) -> Option<String> {
    let doc = evidence::read(root, &seed.path)?;
    if fingerprint(&doc) != seed.hash {
        return None;
    }
    let (name, lead) = links::component(&seed.path, &doc)?;
    let mut targets = doc
        .lines()
        .skip(1)
        .take_while(|line| line.trim() != "---")
        .filter_map(|line| line.strip_prefix("source: ").map(str::trim));
    if name != owner
        || targets.next()? != path
        || targets.next().is_some()
        || lead.first()? != &seed.line
    {
        return None;
    }
    let n = *lead.get(1)?;
    if n > seed.line + 2 {
        return None;
    }
    let s = evidence::line(doc.lines().nth(n - 1)?)?;
    (s.contains(&format!("`{owner}Content`")) && !s.contains(['禁', '勿', '不'])).then_some(s)
}

// Replace icon claims with the checked composition. A summary can join a
// separate, complete default from the guide to an icon claim with a comma.
// Only retain it if the guide states it independently, including all qualifiers.
fn without_icon_claims(text: &str, guide: &str) -> String {
    fn wording(s: &str) -> String {
        s.trim()
            .trim_start_matches("指南说明")
            .replacen("默认的", "默认", 1)
            .replace(['`', ' '], "")
    }
    let mut kept = String::new();
    for sentence in text.split_inclusive(['。', '；', ';']) {
        if !sentence.contains("图标") && !sentence.to_ascii_lowercase().contains("icon") {
            kept.push_str(sentence);
        } else if let Some((prefix, _)) = sentence.split_once(['，', ','])
            && !prefix.contains("图标")
            && !prefix.to_ascii_lowercase().contains("icon")
            && prefix.contains("默认")
            && guide
                .split(['。', '；', ';'])
                .any(|s| wording(s) == wording(prefix))
        {
            kept.push_str(prefix);
            kept.push('。');
        }
    }
    kept
}

// A shortened finding may have dropped the default entirely. Require a
// self-contained statement in the selected guide and the actual child slot.
fn direct_body(guide: &str, code: &str) -> bool {
    code.contains("{children}")
        && guide.split(['。', '；']).any(|s| {
            let Some((variant, rest)) = s
                .trim()
                .strip_prefix("默认的 `")
                .and_then(|s| s.split_once("` 样式"))
            else {
                return false;
            };
            identifier(variant)
                && code.contains(&format!("\"{variant}\""))
                && rest.strip_suffix("直接显示正文").is_some_and(|s| {
                    s.is_empty()
                        || s.strip_prefix('在')
                            .and_then(|s| s.strip_suffix('上'))
                            .is_some_and(|surface| {
                                !surface.is_empty()
                                    && surface.chars().count() <= 8
                                    && surface.ends_with(['底', '色'])
                                    && !surface.contains(['，', '时', '不', '仅', '无', '若', '非'])
                            })
                })
        })
}

pub(super) fn describe(
    root: &Path,
    check: &Finding,
    title: &str,
    text: &str,
    lines: &[Value],
) -> Option<Value> {
    let refs = if check.relation == Relation::Partial {
        Some(&check.current_rule.as_ref()?.refs)
    } else {
        None
    };
    let mut selected: Vec<_> = check
        .sources
        .iter()
        .zip(lines)
        .enumerate()
        .filter(|(i, _)| refs.is_none_or(|ids| ids.contains(&(i + 1))))
        .map(|(_, pair)| pair)
        .collect();
    // If the scoped guide identifies a component, an embedded component
    // mentioned in the same paragraph cannot supply its props.
    let subjects = selected
        .iter()
        .filter_map(|(_, row)| row["guideSubject"].as_str())
        .collect::<HashSet<_>>();
    if subjects.len() > 1 {
        return None;
    }
    // A partial finding can cite just the guide's introductory paragraph
    // even though its sources also include the component's destructuring.
    // Rejoin only that declaration, never the excluded finding or example.
    // The guide must name this one implementation and document composition
    // in its adjacent paragraph. Both file fingerprints are checked again.
    if refs.is_some()
        && let [(seed, row)] = selected.as_slice()
        && let Some(name) = row["guideSubject"].as_str()
        && row["kind"] == "guide"
        && let Some((source, declaration)) = check.sources.iter().zip(lines).find(|(r, v)| {
            v["kind"] == "code"
                && r.path.ends_with(".tsx")
                && !r.path.starts_with("docs/")
                && v["text"]
                    .as_str()
                    .is_some_and(|s| mentions(s, "children") && s.contains('{') && s.contains('}'))
                && adjacent_composition(root, seed, &r.path, name).is_some()
        })
    {
        selected.push((source, declaration));
    }
    let mut visited = HashSet::new();
    let mut result = None;
    for (source, row) in &selected {
        let path = &source.path;
        if row["kind"] != "code"
            || !path.ends_with(".tsx")
            || path.starts_with("docs/")
            || !visited.insert(path)
        {
            continue;
        }
        let code = evidence::read(root, path)?;
        if fingerprint(&code) != source.hash {
            return None;
        }
        let Some(name) = owner(&code, path) else {
            continue;
        };
        if !subjects.is_empty() && !subjects.contains(name.as_str()) {
            continue;
        }
        let Some(fields) = declared(&code, &name) else {
            continue;
        };
        let mut guide = String::new();
        let mut cited = String::new();
        for (r, v) in &selected {
            if v["guideSubject"] == name {
                guide.push_str(v["text"].as_str()?);
                guide.push(' ');
            }
            if r.path == *path {
                cited.push_str(v["text"].as_str()?);
                cited.push(' ');
            }
        }
        let props = fields
            .iter()
            .filter(|(key, _)| {
                mentions(text, key) || mentions(&cited, key) || mentions(&guide, key)
            })
            .map(|(&key, &ty)| (key, ty))
            .collect::<BTreeMap<_, _>>();
        if props.is_empty()
            || props.len() > 24
            || (!names_owner(path, &name, title)
                && !names_owner(path, &name, text)
                && guide.is_empty()
                && !selected.iter().any(|(_, v)| {
                    v["kind"] == "guide"
                        && names_owner(path, &name, v["text"].as_str().unwrap_or_default())
                }))
        {
            continue;
        }
        if result.is_some() {
            return None;
        }
        let mut fact = text.to_owned();
        let mut api = json!({"component":name,"verifiedProps":props.keys().collect::<Vec<_>>()});
        let scoped = format!("{cited} {guide}");
        let guides = selected
            .iter()
            .filter(|(_, row)| row["kind"] == "guide" && row["guideSubject"].is_null())
            .filter_map(|(_, row)| row["text"].as_str())
            .collect::<Vec<_>>();
        add_choices(&mut api, &code, &scoped, &name, &props, &guides);
        if let Some(rule) = selected
            .iter()
            .filter(|(_, v)| v["kind"] == "guide")
            .find_map(|(_, v)| preference(&api, v["text"].as_str()?))
        {
            api["preferenceRule"] = json!(rule);
        }
        if let Some(rule) = combination(&code, &name, &scoped, &props) {
            api["combinationRule"] = json!(rule);
        }
        // Keep icon composition separate from an adjacent status label. Never
        // infer a prop from ReactNode, another component or the caller's guess.
        if !guide.is_empty()
            && !guide.contains("图标")
            && (selected.len() == check.sources.len() || refs.is_some() && subjects.len() == 1)
            && mentions(&cited, "children")
            && code.contains("{children}")
            && mentions(&code, &format!("{name}Content"))
            && let Some((seed, _)) = selected.iter().find(|(_, v)| v["guideSubject"] == name)
            && let Some(extra) = adjacent_composition(root, seed, path, &name)
            && icon_placement(&extra, &name, &fields)
        {
            guide.push_str(&extra);
        }
        if icon_placement(&guide, &name, &fields) {
            fact = without_icon_claims(text, &guide);
            if direct_body(&guide, &code) {
                api["bodyDefault"] = json!("默认样式直接显示正文。");
            }
            let content = format!("{name}Content");
            let before = if mentions(&guide, &content) && mentions(&code, &content) {
                format!("正文 {content}")
            } else {
                "正文".to_owned()
            };
            if optional_icon(&code, &guide, &cited) {
                api["iconRule"] = json!("前置图标可省略。各样式均不自动添加图标。");
            }
            api["composition"] = json!(format!(
                "前置图标由调用方显式作为子元素放在{before}前。图标专用属性是否存在尚未证实，标签属性不用于传图标。"
            ));
            if props.contains_key("badge")
                && guide.contains("Badge")
                && guide.contains("badge")
                && guide.contains("子元素")
                && guide.contains("属性")
            {
                api["label"] = json!("标签或徽标可用 Badge 子元素或 badge 属性显式传入。");
                if omitted_badge(&code, &guide, &name) {
                    api["labelDefault"] =
                        json!("未传 badge 且未放入 Badge 子元素时，默认不显示标签或徽标。");
                }
            }
        }
        let fact = without_unknown_guard(&fact, &api, &scoped);
        result = Some(json!({"projectFact":fact,"componentApi":api}));
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_generated_visibility_clause_cannot_override_a_checked_guard() {
        let api =
            json!({"controlledOption":{"condition":"同时提供 mode 和 onModeChange 时启用。"}});
        let text = "保留已选值。菜单在设置内，仅在 preview 模式时显示，并记录日志。外部管理状态。";
        assert_eq!(
            without_unknown_guard(text, &api, "mode"),
            "保留已选值。菜单在设置内。外部管理状态。"
        );
        assert_eq!(without_unknown_guard(text, &json!({}), "mode"), text);
        assert_eq!(without_unknown_guard(text, &api, "preview 模式"), text);
        for text in [
            "仅在 mode 和 onModeChange 同时提供时显示。",
            "仅在导出时显示。",
            "只有 preview 时才写文件。",
        ] {
            assert_eq!(without_unknown_guard(text, &api, ""), text);
        }
    }

    #[test]
    fn keep_only_independently_documented_defaults_when_separating_icon_claims() {
        let text = "摘要。指南说明默认 plain 样式显示正文，图标是否可选未知。";
        let guide = "默认的 `plain` 样式显示正文。前置图标显式传入。";
        let lead = "默认的 `plain` 样式在浅色底上直接显示正文。";
        let code = r#"variant = "plain"; <div>{children}</div>"#;
        assert!(direct_body(lead, code));
        assert!(!direct_body(&lead.replace("直接", "不直接"), code));
        assert!(!direct_body(
            &lead.replace("浅色底", "手机上，仅在浅色底"),
            code
        ));
        assert!(!direct_body(lead, "{children}"));
        assert!(!direct_body(lead, r#"variant = "plain""#));
        assert_eq!(
            without_icon_claims(text, guide),
            "摘要。指南说明默认 plain 样式显示正文。"
        );
        for scoped in [
            "默认 plain 样式显示正文，但有图标时改为紧凑布局。",
            "仅在桌面默认 plain 样式显示正文。",
            "默认 plain 样式隐藏正文。",
        ] {
            assert_eq!(without_icon_claims(text, scoped), "摘要。");
        }
    }

    #[test]
    fn omitted_label_needs_a_guard_and_explicit_composition() {
        let code = r#"const Notice = forwardRef<HTMLDivElement, NoticeProps>(
  ({ badge, children }, ref) => {
    const tag = badge == null || isEmpty(badge) ? null : <Badge>{badge}</Badge>;
    return (<div>{tag} {children}</div>);
  }
);"#;
        let guide = "Badge 由调用方显式传入。";
        assert!(omitted_badge(code, guide, "Notice"));
        assert!(!omitted_badge(code, "支持 Badge。", "Notice"));
        assert!(!omitted_badge(code, guide, "Other"));
        for changed in [
            code.replace("badge, children", "badge = true, children"),
            code.replace(" ? null", " ? <Badge />"),
            code.replace(" || ", " && "),
            code.replace("{children}", "{children}<Badge/>"),
        ] {
            assert!(!omitted_badge(&changed, guide, "Notice"));
        }
    }
    #[test]
    fn only_direct_members_of_owner_and_linked_base_are_allowed() {
        let code = r#"type CardBaseProps = Other & {
  label?: string;
  data?: {
    icon: string;
  };
  accessToken?: string;
};
export type CardProps = CardBaseProps &
  (
    | {
        mode?: "quiet";
        tone?: never;
      }
    | {
        mode: "loud";
        tone: Level;
      }
  );
export interface ChildProps {
  prefix?: string;
}
"#;
        assert_eq!(owner(code, "ui/card.tsx").as_deref(), Some("Card"));
        assert_eq!(owner(code, "ui/button.tsx"), None);
        let props = declared(code, "Card").unwrap();
        let rule = combination(code, "Card", "quiet loud", &props).unwrap();
        assert!(rule.contains("禁止传 tone") && rule.contains("必须传 tone"));
        assert!(combination(code, "Card", "quiet", &props).is_none());
        assert!(
            combination(
                &code.replace("tone: Level", "tone?: Level"),
                "Card",
                "quiet loud",
                &props
            )
            .is_none()
        );
        assert!(
            combination(
                &code.replace("tone?: never", "tone?: Level"),
                "Card",
                "quiet loud",
                &props
            )
            .is_none()
        );
        assert!(!mentions("card-picker-01", "card"));
        assert_eq!(
            declared(code, "Card")
                .unwrap()
                .into_keys()
                .collect::<Vec<_>>(),
            ["data", "label", "mode", "tone"]
        );
        assert!(declared(&format!("{code}\ninterface CardProps {{}}"), "Card").is_none());
    }

    #[test]
    fn a_controlled_option_needs_the_matching_type_guard_and_choices() {
        let code = r#"export type PickerMode = "auto" | "manual";
export interface PickerLabels {
  mode: string;
}
export interface PickerProps {
  mode?: PickerMode;
  onModeChange?: (mode: PickerMode) => void;
}
if (mode && onModeChange) show(["manual", "auto"])
"#;
        let guard = r#"if (mode && onModeChange) show(["manual", "auto"])"#;
        let fields = declared(code, "Picker").unwrap();
        let derive = |s: &str| {
            let mut api = json!({});
            add_choices(&mut api, code, s, "Picker", &fields, &[]);
            api
        };
        let api = derive(guard);
        assert_eq!(api["choicesByProp"]["mode"], json!(["auto", "manual"]));
        assert_eq!(api["controlledOption"]["onChangeProp"], "onModeChange");
        let different = code.replace("(mode: PickerMode)", "(event: MouseEvent)");
        let mut unrelated = json!({});
        add_choices(
            &mut unrelated,
            &different,
            guard,
            "Picker",
            &declared(&different, "Picker").unwrap(),
            &["mode and onModeChange"],
        );
        assert!(unrelated["controlledOption"].is_null());
        assert!(unrelated["changeCallbacks"].is_null());
        let call = derive(r#"onModeChange(value) "auto" "manual""#);
        assert_eq!(
            call["changeCallbacks"]["onModeChange"]["argument"],
            "PickerMode"
        );
        assert!(call["controlledOption"].is_null());
        let no_call = derive(r#"other(value) "auto" "manual""#);
        assert!(no_call["changeCallbacks"].is_null());
        for (guide, paired) in [
            (&["mode", "onModeChange"][..], false),
            (&["modes, onModeChange"][..], false),
            (&["mode and onModeChange"][..], true),
        ] {
            let mut api = json!({});
            add_choices(
                &mut api,
                code,
                r#""auto" "manual""#,
                "Picker",
                &fields,
                guide,
            );
            assert_eq!(
                api["changeCallbacks"]["onModeChange"]["argument"] == "PickerMode",
                paired
            );
            assert!(api["controlledOption"].is_null());
        }
        assert!(
            preference(
                &api,
                "mode 和 onModeChange。保留 auto 这个偏好值，避免覆盖为本次解析的 manual。"
            )
            .unwrap()
            .contains("mode=auto")
        );
        assert!(
            preference(
                &api,
                "mode 和 onModeChange。保留 auto 偏好，避免覆盖为本次解析的 any。"
            )
            .is_none()
        );
        assert!(
            preference(
                &api,
                "mode 和 onModeChange。不要保留 auto 偏好，避免解析 manual。"
            )
            .is_none()
        );
        assert!(preference(&api, "保留 auto 偏好，避免解析 manual。").is_none());
        assert_eq!(derive("if (mode && onModeChange)"), json!({}));
        assert!(derive(&guard.replace("&&", "||"))["controlledOption"].is_null());
        assert!(
            choices(
                "export type TabTone =\n | \"quiet\"\n | \"normal\";",
                "`normal`、`quiet`",
                "TabTone"
            )
            .is_some()
        );
        assert!(
            choices(
                "export type TabTone = \"quiet\" | \"normal\";",
                "`quiet`",
                "TabTone"
            )
            .is_none()
        );
        assert!(names_owner(
            "blocks/picker-01/picker.tsx",
            "Picker",
            "由 `picker-01` 提供"
        ));
        assert!(!names_owner(
            "blocks/picker-01/picker.tsx",
            "Picker",
            "sub-picker-01"
        ));
        assert!(!icon_placement(
            "显式传入。不要将图标放在正文前。",
            "Picker",
            &fields
        ));
        assert!(!icon_placement(
            "显式传入。将图标放在 `AnotherContent` 前。",
            "Picker",
            &fields
        ));
    }

    #[test]
    fn no_optional_icon_claim_when_implementation_supplies_a_fallback() {
        let guide = "图标或标签由调用方显式传入。";
        let code = " * Pass an icon as a child.\n<div>{children}</div>";
        assert!(optional_icon(code, guide, "children"));
        assert!(!optional_icon(
            &format!("{code}\n<FallbackIcon />"),
            guide,
            "children"
        ));
        assert!(!optional_icon(
            code,
            &format!("{guide}图标为必填。"),
            "children"
        ));
        assert!(!optional_icon(code, guide, "className"));
    }
}
