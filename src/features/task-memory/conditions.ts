import type { ProjectFacts } from "./types";

type Citation = NonNullable<ProjectFacts["sources"]>[number];
type Group = NonNullable<ProjectFacts["linked"]>;
type State = { mobile: boolean; open: boolean; read: boolean; total: number };
type Receiver = (mobile: boolean, open: boolean) => string;

const conflict = {
  kind: "conflict" as const,
  lines: ["【条件与原文不一致】只提供所选原文，请重新核对条件和结论。"],
};
const device = (mobile: boolean) => (mobile ? "手机" : "桌面");
const position = (open: boolean) => (open ? "展开" : "折叠");

// Accept only the two identifiers and operators whose source the service
// verified. Re-evaluate the actual guard without executing repository code.
function sidebar(group: Group, rows: Citation[], task: string) {
  const [value, gate, yes, no] = rows;
  const cases = group.cases ?? [];
  const guard = gate?.text.match(
    /^\{(!?isMobile|!?open) (&&|\|\|) (!?isMobile|!?open) \? \($/,
  );
  if (
    !cases.some((c) => c.when.includes("isMobile=")) &&
    !(guard && rows.some((r) => r.text.endsWith(" = useSidebar();")))
  )
    return;
  if (!guard || !yes || !no) return conflict;
  const owner = rows.findIndex(
    (r, i) =>
      i >= 4 &&
      /^const \{ [\w, ]+ \} = useSidebar\(\);$/.test(r.text) &&
      /\bisMobile\b/.test(r.text) &&
      /\bopen\b/.test(r.text),
  );
  const name = value.text.match(/^const (\w+) = /)?.[1];
  const binding = (row: Citation) => {
    const prefix = row.text.split("={" + name + "}");
    if (prefix.length !== 2) return;
    const match = prefix[0].match(/<([A-Z]\w*)\b[^<>]*\s(\w+)$/);
    return match && match[1] + "." + match[2];
  };
  const on = binding(yes),
    off = binding(no);
  if (
    !name ||
    !on ||
    !off ||
    on === off ||
    owner < 0 ||
    guard[1].replace("!", "") === guard[3].replace("!", "")
  )
    return conflict;
  const receiver: Receiver = (mobile, open) => {
    const test = (s: string) =>
      (s.endsWith("isMobile") ? mobile : open) !== s.startsWith("!");
    const active =
      guard[2] === "&&"
        ? test(guard[1]) && test(guard[3])
        : test(guard[1]) || test(guard[3]);
    return active ? on : off;
  };
  const refs = [1, 2, 3, owner].map((i) => group.sources[i]);
  const targets = cases.filter((c) => c.sources.length > 1);
  if (targets.length !== 4) return conflict;
  const byReceiver = new Map<string, string[]>();
  const lines: string[] = [];
  for (const mobile of [true, false])
    for (const open of [false, true]) {
      const target = receiver(mobile, open);
      const states = byReceiver.get(target) ?? [];
      states.push(device(mobile) + position(open));
      byReceiver.set(target, states);
    }
  for (const open of [false, true]) {
    const pair: string[] = [];
    for (const mobile of [true, false]) {
      const item = targets.find((c) =>
        c.when.includes("isMobile=" + mobile + ", open=" + open),
      );
      const target = receiver(mobile, open);
      if (
        !item ||
        item.sources.length !== refs.length ||
        !refs.every((id) => item.sources.includes(id)) ||
        item.result !== target + " 使用 " + name
      )
        return conflict;
      pair.push(device(mobile) + " " + item.result);
    }
    lines.push("- 同为" + position(open) + " → " + pair.join("，"));
  }
  for (const [target, states] of byReceiver)
    lines.push(
      "- 反查 " +
        target +
        " 使用 " +
        name +
        " ← 仅有 " +
        states.length +
        " 种可能（" +
        states.join("、") +
        "）。",
    );

  const computed = value.text.match(/^const \w+ = read \? 0 : (\w+)\.length;$/);
  if (!computed) {
    if (
      cases.some(
        (c) => c.result.endsWith(".length") && c.when.includes("read 为"),
      )
    )
      return conflict;
    // Other variables can be compared by host but have no known numeric semantics.
    return {
      kind: "comparison" as const,
      lines: [
        "【分支与接收组件】" + value.path,
        ...lines,
        "传入组件的值不能证明屏幕实际显示的内容。",
      ],
    };
  }
  const amount = computed[1] + ".length";
  const values = cases.filter((c) => c.sources.length === 1);
  if (
    cases.length !== 6 ||
    !["0", amount].every((v, i) =>
      values.some(
        (c) =>
          c.sources[0] === group.sources[0] &&
          c.when.includes(i === 0 ? "read 为真" : "read 为假") &&
          c.result === name + " = " + v,
      ),
    )
  )
    return conflict;

  lines.unshift(
    "【已按源码核对各项条件】" +
      value.path +
      "  " +
      [value, gate, yes, no, rows[owner]].map((r) => "L" + r.line).join("、"),
  );
  lines.push(
    "未读 read=false 传 " +
      amount +
      "，已读 read=true 传 0。传入 0 也可能是未读且总数为 0。传值不能证明屏幕实际显示的数字。",
  );
  const trace = task ? transitions(task, receiver) : undefined;
  if (trace)
    lines.push(
      "【本次状态推演】以每行作为一个快照。接收方变更只比较相邻两行的组件与属性，数值改变不算更换接收方。",
      ...trace,
    );
  else {
    for (const m of [true, false]) {
      const closed = receiver(m, false),
        expanded = receiver(m, true);
      lines.push(
        device(m) +
          "（" +
          (m ? "phone" : "desktop") +
          "）折叠 collapsed → 展开 expanded → 再折叠：" +
          [closed, expanded, closed].join(" → ") +
          "。",
      );
    }
    if (task) lines.push("未能唯一确定初始条件或切换顺序，仅列出源码分支。");
  }
  return {
    kind: "sidebar" as const,
    lines,
    summary: trace?.join("\n") ?? lines.at(-1),
  };
}

// Read a bounded sequence of explicit events. Never copy free text or
// interpret it as commands. Missing flags are unknown, not false.
function transitions(task: string, receiver: Receiver) {
  // A question or a quoted prediction is not another state update. Ignore
  // such a suffix only after complete event clauses, before testing negation.
  const input = task
    .toLowerCase()
    .split(
      /[。.;；\n]\s*(?=(?:(?:trace|explain|show|give|which|why|how|what|can|does|is|should|list|answer|someone|somebody)\b|(?:[a-z]+ ){1,4}(?:says?|claims?|thinks?|predicts?|concludes?|assumes?|suggests?|expects?)\b|有人|他说|评审|请(?!求)|逐端|分别写|列出))|[?？]/,
      1,
    )[0];
  if (
    !input ||
    /(?:\b(?:not|never|unless|or|if|toggle|neither|except for|decrease|increase|add|remove|more|another|extra)\b|不确定|不要|并非|假如|如果|或者|新增|增加|减少|删除|\d\.\d)/.test(
      input,
    )
  )
    return;
  const chunks = input
    .split(
      /(?:\.(?!\w)|\b(?:and )?then\b|\bnext\b|\bafter that\b|[;。；]|→|随后|接着|然后|再(?=次?[展开收折切]))/,
    )
    .filter((s) => s.trim());
  if (chunks.length > 12) return;
  const state: Partial<State> = {};
  let both = false;
  const steps: (State & { expected?: string })[] = [];
  for (const part of chunks) {
    if (
      /(?:\d\s*(?:more|fewer|additional)|[+-]\d|[\d,]+\s*(?:items|messages)\b|\b(?:read|open|ismobile)\s*=\s*(?!true\b|false\b)\w|(?:不|未)(?:展开|折叠|收起)|\d{9,})/.test(
        part,
      )
    )
      return;
    const mobile = /\b(?:phone|mobile|ismobile\s*=\s*true)\b|手机|移动端/.test(
      part,
    );
    const desktop = /\b(?:desktop|ismobile\s*=\s*false)\b|桌面|电脑/.test(part);
    const closed =
      /\b(?:collapse[d]?|closed|open\s*=\s*false)\b|收起|折叠/.test(part);
    const open =
      /\b(?:expand(?:ed)?|reopen(?:ed)?|open\s*=\s*true|open the sidebar|sidebar (?:is |starts )?open|open(?=\s*(?:$|,)))\b|展开/.test(
        part.replace(/(?:只变|without changing|keep)\s*open\b/, ""),
      );
    const read =
      /\bread\s*=\s*true\b|\bmark(?:ed)? (?:it |them |all )?(?:as )?read\b|已读/.test(
        part,
      );
    const unread = /\bread\s*=\s*false\b|\bunread\b|未读/.test(part);
    const numbers = Array.from(
      part.matchAll(
        /(?:^|[^\w.,+-])(\d{1,8})\s*(?:(?:unread )?(?:alerts?|notifications?)\b|条(?:未读)?(?:通知|告警|消息))/g,
      ),
    );
    if (numbers.length > 1 || (read && unread) || (open && closed)) return;
    if (mobile && desktop) {
      if (
        steps.length ||
        !/(?:手机[、和与]桌面|桌面[、和与]手机|(?:phone|mobile) and desktop)/.test(
          part,
        )
      )
        return;
      both = true;
    } else if (both && (mobile || desktop)) return;
    if (mobile || desktop) state.mobile = mobile;
    if (closed || open) state.open = open;
    if (read || unread) state.read = read;
    if (numbers.length) state.total = Number(numbers[0][1]);
    if (!(
      mobile ||
      desktop ||
      closed ||
      open ||
      read ||
      unread ||
      numbers.length
    )) {
      return;
    }
    const { mobile: m, open: o, read: r, total } = state;
    if (
      m === undefined ||
      o === undefined ||
      r === undefined ||
      total === undefined
    )
      return;
    const claim = part.match(
      /(?:=>|预期|expect(?:ed)?)\s*([a-z]\w*\.[a-z]\w*)\s*=\s*(\d+)\b/,
    );
    if (
      (part.match(/=>|预期|\bexpect(?:ed)?\b/g)?.length ?? 0) !==
        (claim ? 1 : 0) ||
      (claim && both)
    )
      return;
    steps.push({
      mobile: m,
      open: o,
      read: r,
      total,
      expected: claim ? claim[1] + "=" + claim[2] : undefined,
    });
  }
  if (!steps.length) return;
  const result: string[] = [];
  for (const parallel of both ? [true, false] : [undefined]) {
    let previous: string | undefined,
      changes = 0;
    for (const [i, s] of steps.entries()) {
      const m = parallel ?? s.mobile,
        target = receiver(m, s.open);
      if (previous && previous !== target) changes++;
      previous = target;
      const value = s.read ? 0 : s.total;
      const check = !s.expected
        ? ""
        : s.expected === target.toLowerCase() + "=" + value
          ? "（与预期一致）"
          : "（与预期冲突，以此计算结果为准）";
      result.push(
        i +
          1 +
          ". " +
          device(m) +
          position(s.open) +
          " · " +
          (s.read ? "已读" : "未读") +
          " → " +
          target +
          " = " +
          value +
          check,
      );
    }
    if (steps.length > 1)
      result.push(
        (parallel === undefined ? "" : device(parallel)) +
          "接收方共更换 " +
          changes +
          " 次。",
      );
  }
  return result;
}

// Restrict specialization to explicit panel facts. An absent field mention
// is not proof of absence. No labels, names or business values are echoed.
function panelStates(task: string) {
  const input = task
    .toLowerCase()
    .split(/有人|建议|评审|审核人|请(?!求)|[?？]/, 1)[0];
  const sequential = /第[一二三四]步/.test(input);
  if (sequential && /[甲乙丙丁]|tab [a-d]\b|第[五六七八九十\d]+步/.test(input))
    return;
  const panels = sequential
    ? input.split(/(?=第[一二三四]步)/).filter((s) => /^第[一二三四]步/.test(s))
    : input
        .trim()
        .split(/(?=[甲乙丙丁])|(?:^|[.。;；]\s*)(?=tab [a-d]\b)/)
        .filter((s) => /^(?:[甲乙丙丁]|tab [a-d]\b)/.test(s));
  if (!panels.length || panels.length > 4) return;
  const priorField = sequential
    ? input
        .split("第一步")[0]
        .match(/可独立展示的([\u4e00-\u9fa5]{1,10}?)(?=和|与|，|。)/)?.[1]
    : undefined;
  const facts = new Map<
    string,
    { field: boolean; failed: boolean; empty: boolean; zeroRows: boolean }
  >();
  for (const [i, panel] of panels.entries()) {
    const label = sequential
      ? "第" + "一二三四"[i] + "步"
      : panel.match(/^(?:[甲乙丙丁]|tab [a-d]\b)/)?.[0];
    if (!label || !panel.startsWith(label)) return;
    // Consume the whole action so 所有独立字段 cannot match 有独立字段.
    const remaining = sequential
      ? panel.replace(/移除(?:全部|所有)?独立字段/, "")
      : panel;
    const noFields =
      remaining !== panel ||
      /纯列表|(?:无|没有|不存在)(?:独立|详情)字段|\blist only\b|\bno (?:independent |detail )?fields?\b/.test(
        panel,
      );
    const field =
      (sequential && /保留(?:独立字段|独立的?[^，。]{1,10}字段)/.test(panel)) ||
      (priorField && panel.includes("保留" + priorField)) ||
      /(?:有自己的(?!工具栏|计数|筛选|列表).{0,16}(?:字段|详情|金额|额度|余额|负责人)|有独立(?:字段|金额|详情|键值|属性)|附加键值|独立字段值|has (?:its own|an independent) (?!toolbar|counter|filter|list|column))/.test(
        remaining.replace(/没有独立/g, "").replace(/没有自己的/g, ""),
      );
    const listOnly =
      noFields ||
      (!field &&
        /只有(?:表头|筛选|列)|(?:列标题|表头).{0,12}工具栏.{0,5}计数|\bonly (?:columns|filters|a toolbar)\b/.test(
          panel,
        ));
    const failed = /失败|报错|\bfailed\b/.test(panel);
    const success = /成功|正常返回|\bsuccess/.test(panel);
    const zeroRows = sequential && /(?:^|[^\d.])(?:0|零)\s*[行条]/.test(panel);
    const empty =
      zeroRows || /零行|没有行|列表为空|\[\]|\b0 rows\b/.test(panel);
    if (
      facts.has(label) ||
      field === listOnly ||
      (sequential &&
        /不保留|不移除|未移除|未保留|只移除|仅移除|不再|部分|其中|是否|改为|取消/.test(
          panel,
        )) ||
      (empty && /[1-9]\d*\s*[行条]/.test(panel)) ||
      (success && failed) ||
      /可能|假设|如果|并非|不是|不含|移除|未失败|没有报错|无报错|不为空|\b(?:if|not|might|unless|without)\b/.test(
        remaining,
      )
    )
      return;
    facts.set(label, { field, failed, empty, zeroRows });
  }
  return facts;
}

function layout(group: Group, rows: Citation[], task: string) {
  const cases = group.cases ?? [];
  if (
    rows.length !== 3 ||
    cases.length !== 3 ||
    !rows.every(
      (r, i) =>
        cases[i].sources.length === 1 &&
        cases[i].sources[0] === group.sources[i] &&
        r.text.replace(/^\d+\.\s+/, "") === cases[i].result,
    )
  )
    return conflict;
  const [simple, split, empty] = rows.map((r) => r.text);
  // This table is specific to the documented layout contract. Require each
  // clause independently, including order, error handling and field ownership.
  if (
    /(?:不要|不能|禁止|无需|不得|不再)(?:保留|使用|显示|独立滚动|分栏)|不保留|改为|除非|例外/.test(
      rows.map((s) => s.text).join("\n"),
    )
  )
    return conflict;
  if (
    !simple.includes("--scroll body") ||
    !simple.includes("列表占满正文宽度") ||
    !simple.includes("工具栏和列值无需单独建栏") ||
    !split.includes("--scroll columns") ||
    !split.includes("两栏独立滚动") ||
    !split.includes("窄屏先列表再详情，共用 PageBody 滚动") ||
    !split.includes("禁止直接复用基本信息") ||
    !empty.includes("或 Empty") ||
    !split.includes("保留数字 0") ||
    !split.includes("属于当前页签") ||
    !empty.includes("空列表仍可有独立字段") ||
    !empty.includes("加载失败不能当作空数据")
  )
    return;
  const width = split.match(
    /xl 起左栏 ([1-9]\d*(?:\.\d+)?rem)，右侧列表占满余宽/,
  );
  if (!width) return;
  const lines = [
    "【布局判断已核对】" +
      rows[0].path +
      "  " +
      rows.map((r) => "L" + r.line).join("、"),
    "纯列表描述内容结构，空列表描述数据状态。先按每个页签自己的独立字段选一行，再叠加请求状态。",
  ];
  const panels = task ? panelStates(task) : undefined;
  const summaries = new Map<boolean, string>();
  for (const field of [true, false]) {
    const wide = field
      ? "两栏，左侧 " +
        width[1] +
        " 放本页签的独立字段，右侧列表占余宽，左右各自滚动"
      : "单栏列表占满正文，无左栏，正文滚动";
    const narrow = field
      ? "先列表后详情，共用 PageBody 滚动"
      : "仅列表，无详情栏，正文滚动";
    summaries.set(field, "宽屏" + wide + "。窄屏" + narrow + "。");
    lines.push(
      field
        ? "有独立字段（数值为 0 仍保留字段并显示 0）"
        : "无独立字段（含仅有表头、列值、筛选或工具栏计数的列表）",
      "- 宽屏：" + wide + "。",
      "- 窄屏：" + narrow + "。",
    );
  }
  lines.push(
    "工具栏计数 0 是列表的数量，留在列表内，不产生独立字段。不能为对齐而复制其他页签的字段或基本信息。",
    "成功零行 → 列表区为空态。请求失败 → 单独处理错误，不能当作空态。两者都不改变已有独立字段或上述滚动归属。切换字段时重新选行。",
    "逐页给出宽屏栏位与滚动、窄屏顺序与滚动、零值归属。",
  );
  if (panels) {
    lines.push("【本次页签推演】");
    for (const [label, { field, failed, empty, zeroRows }] of panels) {
      const status = failed
        ? "请求失败，不能用空态。"
        : empty
          ? "列表为空。"
          : "";
      lines.push(
        label +
          " · " +
          (field
            ? zeroRows
              ? "保留独立字段。0 是列表行数，不能据此给独立字段赋值。"
              : "独立字段，保留零值。"
            : failed
              ? "纯列表。不能从错误推断有计数或把行数写成 0。"
              : "纯列表，自带计数不另设栏。") +
          status +
          summaries.get(field),
      );
    }
  } else if (task) lines.push("未能确定各页签的独立字段，仅列出规则。");
  return {
    kind: "layout" as const,
    lines,
    summary: panels ? lines.slice(-panels.size).join("\n") : lines.at(-1),
  };
}

export function checkConditions(
  facts: ProjectFacts,
  selected: Citation[],
  task = "",
) {
  const group = facts.linked;
  if (
    !group ||
    group.kind === "guide" ||
    !["supported", "partial"].includes(facts.relation)
  )
    return;
  const rows: Citation[] = [];
  for (const id of group.sources) {
    const row = facts.sources?.[id - 1];
    if (!row || !selected.includes(row)) return;
    if (
      row.kind !== (group.kind === "branches" ? "code" : "guide") ||
      (rows.length && rows[0].path !== row.path) ||
      rows.some((r) => r.line === row.line)
    )
      return conflict;
    rows.push(row);
  }
  if (group.kind === "variants")
    return layout(group, rows, task.length <= 600 ? task.trim() : "");
  return sidebar(group, rows, task.length <= 600 ? task.trim() : "");
}
