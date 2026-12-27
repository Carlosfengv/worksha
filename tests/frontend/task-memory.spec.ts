import { test, expect } from "@playwright/test";
import {
  citationId,
  guideRoles,
  relatedCitations,
  guideUsage,
  knowledgeBrief,
} from "../../src/features/task-memory/brief";

import { layoutFacts, sidebarFacts } from "./task-memory-conditions";

test("按源码执行连续状态，独立检查属性与数值，原任务不复制", () => {
  const facts = sidebarFacts();
  const ids = new Set(relatedCitations(facts));
  const ask = (q: string) => knowledgeBrief("交接", facts, ids, q);
  const result = ask(
    "PrivateProject phone collapsed, 17 unread alerts. Switch to desktop, then expand and mark all as read. Then collapse. Then read=false",
  );
  expect(result).toContain("1. 手机折叠 · 未读 → Amount.value = 17");
  expect(result).toContain("2. 桌面折叠 · 未读 → Compact.count = 17");
  expect(result).toContain("3. 桌面展开 · 已读 → Amount.value = 0");
  expect(result).toContain("4. 桌面折叠 · 已读 → Compact.count = 0");
  expect(result).toContain("5. 桌面折叠 · 未读 → Compact.count = 17");
  expect(result).toContain("接收方共更换 3 次");
  expect(result).not.toContain("PrivateProject");
  const commented = ask(
    "Mobile sidebar closed, 12 alerts, read=false. Next move to desktop. Then read=true. Our designer thinks the phone never receives any count. Is that right?",
  );
  expect(commented).toContain("3. 桌面折叠 · 已读 → Compact.count = 0");
  expect(commented).toContain("接收方共更换 1 次");
  expect(commented).not.toContain("designer");
  expect(
    ask("Phone collapsed, 0 unread alerts. Switch to desktop. Add 2 alerts."),
  ).not.toContain("本次状态推演");
  expect(
    ask("Desktop, open=false, read=false, 0 alerts => Compact.count=0"),
  ).toContain("与预期一致");
  expect(ask("手机展开，3 条未读告警，预期 Wrong.count=0")).toContain(
    "与预期冲突",
  );
  const parallel = ask("手机和桌面各有 5 条未读通知，均折叠。展开。再折叠。");
  expect(parallel).toContain("手机接收方共更换 0 次");
  expect(parallel).toContain("桌面接收方共更换 2 次");
  for (const input of [
    "mobile with 4 unread alerts",
    "phone, collapsed, read=true and read=false, 9 alerts",
    "phone collapsed with 3 unread alerts then add 1 alert",
    "phone collapsed with 10 unread alerts then desktop or phone",
    "手机折叠，-1 条未读通知",
    "手机展开，3 条未读通知，预期 foo",
  ]) {
    expect(ask(input)).not.toContain("本次状态推演");
  }
});
test("反转表达式或篡改某个引用时不能交接冲突结论", () => {
  const facts = sidebarFacts(),
    ids = new Set(relatedCitations(facts));
  facts.linked.cases.reverse();
  const ask = () =>
    knowledgeBrief("交接", facts, ids, "手机展开，3 条未读通知。切到桌面。");
  expect(ask()).toContain("本次状态推演");
  facts.sources[1].text = "{open || isMobile ? (";
  expect(ask()).toContain("条件与原文不一致");
  expect(ask()).not.toMatch(/本次状态推演|反查/);
  facts.sources[1].text = "{!isMobile && !open ? (";
  facts.linked.cases[0].result = "n = 0";
  expect(ask()).toContain("条件与原文不一致");
  ids.delete(citationId(facts.sources[4]));
  expect(ask()).not.toMatch(/本次状态推演|useSidebar|反查/);
  expect(
    knowledgeBrief("交接", { ...facts, relation: "stale" }, ids, "手机折叠"),
  ).toBeNull();
});
test("独立字段零值、列计数和加载失败分开判定，窄屏滚动不沿用宽屏", () => {
  const facts = layoutFacts(),
    ids = new Set(relatedCitations(facts));
  const ask = (q: string) => knowledgeBrief("交接", facts, ids, q);
  const summary = ask(
    "甲有自己的账期字段值 0，列表失败。乙只有列标题和工具栏计数 0，成功零行。",
  );
  expect(summary).toMatch(
    /甲 · 独立字段，保留零值。请求失败.*21rem.*左右各自滚动.*先列表后详情/,
  );
  expect(summary).toMatch(
    /乙 · 纯列表.*列表为空.*无左栏.*窄屏仅列表.*正文滚动/,
  );
  expect(ask("甲有独立字段，也没有独立字段。")).not.toContain("本次页签推演");
  expect(
    ask("甲另有自己的配额字段值为 0，但列表请求报错。乙只有筛选。"),
  ).toContain("甲 · 独立字段，保留零值。请求失败");
  expect(ask("甲只有表头，列表请求报错。")).toContain("不能从错误推断有计数");
  expect(
    ask(
      "第一步移除独立字段，第二步保留独立字段，列表返回 0 行。审核人认为第二步不对。",
    ),
  ).toContain("第二步 · 保留独立字段");
  expect(ask("甲有零行")).not.toContain("本次页签推演");
  expect(ask("第一步移除所有独立字段，第二步保留独立字段。")).toContain(
    "第一步 · 纯列表",
  );
  const steps = ask(
    "有可独立展示的地址和订单列表。第一步清到 0 行但保留地址，第二步移除全部独立字段并恢复 20 行。",
  );
  expect(steps).toMatch(
    /第一步 · 保留独立字段。0 是列表行数.*宽屏两栏.*共用 PageBody/,
  );
  expect(steps).toMatch(/第二步 · 纯列表.*宽屏单栏.*正文滚动/);
  for (const input of [
    "第一步保留独立字段，第三步移除独立字段。",
    "第一步移除部分独立字段。",
    "第一步移除独立字段但保留独立字段。",
    "第一步清到 0 行但保留名称。",
    "第一步不移除独立字段。",
  ])
    expect(ask(input)).not.toContain("本次页签推演");
  facts.sources[1].text = facts.sources[1].text.replace("21rem", "32rem");
  expect(ask("甲有独立字段")).toContain("条件与原文不一致");
  ids.delete(citationId(facts.sources[1]));
  expect(ask("甲有独立字段")).not.toMatch(/21rem|32rem|本次页签推演/);
});
test("推演仅在选齐证据后可用，复制前重查，取消选附清除场景", async ({
  page,
  context,
}) => {
  await context.grantPermissions(["clipboard-read", "clipboard-write"]);
  for (const stale of [false, true]) {
    await page.goto(
      "/tests/frontend/task-memory.html?restart&history&topics&status=uncertain&fact&simulate" +
        (stale ? "&changeOnCopy" : ""),
    );
    await page
      .locator("tbody tr")
      .first()
      .getByRole("button", { name: "查看详情" })
      .click();
    const panel = page.getByLabel("项目事实核验");
    const input = panel.getByRole("textbox", { name: /推演本次任务/ });
    await expect(input).toHaveCount(0);
    const select = panel.getByRole("button", { name: /附上全部依据/ });
    await select.click();
    await input.fill("手机折叠，4 条未读通知。切到桌面。");
    await expect(page.getByLabel("交接预览")).toBeVisible();
    await expect(page.getByLabel("交接预览")).toContainText(
      "2. 桌面折叠 · 未读 → Compact.count = 4",
    );
    await page.evaluate(() => navigator.clipboard.writeText("previous"));
    await page.getByRole("button", { name: "复制交接摘要" }).click();
    if (stale) {
      await expect(page.getByRole("alert").first()).toBeVisible();
      expect(await page.evaluate(() => navigator.clipboard.readText())).toBe(
        "previous",
      );
    } else {
      await expect
        .poll(() => page.evaluate(() => navigator.clipboard.readText()))
        .toContain("Compact.count = 4");
      await select.click();
      await expect(input).toHaveCount(0);
      await select.click();
      await expect(input).toHaveValue("");
    }
  }
});

test("选型只在定义和用法共同选附时注明用法的主语", () => {
  const sources = [
    "`Metric` 表示统计量，Label 用于说明文字。",
    "嵌入 Panel 时使用 compact，level 优先于 tone。",
    "除非冻结，否则每次更新。",
  ].map((text, i) => ({
    text,
    path: "docs/metric.md",
    line: i + 8,
    kind: "guide" as const,
  }));
  const facts = {
    relation: "supported" as const,
    linked: {
      kind: "guide" as const,
      subject: "Metric",
      sources: [1, 2],
      text: sources[0].text,
    },
    exceptions: [{ source: 3, text: sources[2].text, local: true }],
  };
  const selected = new Set(sources.map(citationId));
  const full = knowledgeBrief("原话", { ...facts, sources }, selected);
  expect(full).toContain(
    "保留原文列举的适用容器，分清 Metric 和容器各自的属性",
  );
  expect(full).toContain("单列项目是否采纳");
  expect(full).toContain("Metric 的用法（L9）· 嵌入 Panel");
  expect(full).toContain("level 优先于 tone");
  expect(full).toContain("例外或限制");
  expect(full).toContain("同一场景只给出一项一致的结论");
  selected.delete(citationId(sources[0]));
  selected.delete(citationId(sources[2]));
  const partial = knowledgeBrief("原话", { ...facts, sources }, selected);
  expect(partial).not.toMatch(
    /Metric|统计量|冻结|Label|同一指南|单列项目是否采纳/,
  );
  expect(partial).toContain("嵌入 Panel");
  expect(
    knowledgeBrief("原话", { ...facts, sources, relation: "stale" }, selected),
  ).toBeNull();
});

test("同名属性分别保留取值条件，交接不跨指南移用属性", () => {
  const text =
    'level 优先于 shade。普通场景使用 `shade="soft"`；嵌入选中容器时使用 `shade="auto"`，自动取色。';
  expect(guideUsage(text)).toEqual([
    "level 优先于 shade。",
    '普通场景 → `shade="soft"`；',
    '嵌入选中容器时 → `shade="auto"`，自动取色。',
  ]);
  for (const ambiguous of [
    text.replace("普通", "禁止在普通"),
    text.replace("soft", "auto"),
    text.replace("shade=", "other="),
  ]) {
    expect(guideUsage(ambiguous)).toEqual([ambiguous]);
  }
  const sources = [
    "Meter 展示当前进度。",
    text,
    "StatusMenu 组合 Meter 作为入口。",
  ].map((s, i) => ({
    kind: "guide" as const,
    path: i === 2 ? "docs/status-menu.md" : "docs/meter.md",
    guideSubject: i === 2 ? "StatusMenu" : "Meter",
    line: i + 10,
    text: s,
  }));
  const facts = {
    relation: "partial" as const,
    linked: {
      kind: "guide" as const,
      subject: "Meter",
      sources: [1, 2],
      text: sources[0].text,
    },
    sources,
  };
  const selected = new Set(sources.map(citationId));
  const full = knowledgeBrief("原话", facts, selected);
  expect(full).toContain('Meter 的用法（L11）· 普通场景 → `shade="soft"`');
  expect(full).toContain(
    'Meter 的用法（L11）· 嵌入选中容器时 → `shade="auto"`',
  );
  expect(full).toContain("StatusMenu（docs/status-menu.md#L12）");
  const condition = { text: '普通场景使用 `shade="soft"`', source: 2 };
  const scoped = knowledgeBrief(
    "原话",
    { ...facts, conditions: [condition] },
    selected,
  );
  expect(scoped).toContain('普通场景 → `shade="soft"`');
  expect(scoped).not.toContain("适用条件（docs/meter.md#L11）");
  expect(scoped).toContain(text);
  selected.delete(citationId(sources[2]));
  expect(knowledgeBrief("原话", facts, selected)).not.toContain("StatusMenu");
  selected.delete(citationId(sources[0]));
  expect(
    knowledgeBrief("原话", { ...facts, conditions: [condition] }, selected),
  ).toContain("适用条件（docs/meter.md#L11）");
  expect(knowledgeBrief("原话", facts, selected)).not.toMatch(
    /Meter| → |同时传入/,
  );
});

test("指南有明确分工才按用途列出各组件，保留后文和限制", () => {
  const text = "`Meter` 展示进度，与表达单位的 `Label` 分工明确。只读。";
  expect(guideRoles(text, "Meter")).toEqual([
    "进度 → Meter",
    "单位 → Label。只读。",
  ]);
  expect(guideRoles(text, "Label")).toEqual([text]);
  const other = text.replace("单位", "不支持的单位");
  expect(guideRoles(other, "Meter")).toEqual([other]);
});

test("同一条明确的优先级覆盖各取值，缺少依据时不补推", () => {
  const intro = "`state` 直接复用 `Step`（`ok`、`error`），优先于 `shade`。";
  const cases =
    '普通场景使用 `shade="soft"`；嵌入选中容器时使用 `shade="auto"`。';
  expect(guideUsage(intro + cases).slice(-2)).toEqual([
    '同时传入 `state` 和 `shade="soft"` → `state` 优先。',
    '同时传入 `state` 和 `shade="auto"` → `state` 优先。',
  ]);
  for (const paragraph of [
    cases,
    "仅加载时" + intro + cases,
    intro.replace("shade", "size") + cases,
    intro + cases + "禁用状态例外。",
    intro + cases.replace("。", "，此时反向覆盖。"),
  ]) {
    expect(guideUsage(paragraph).join("")).not.toContain("同时传入");
  }
});

test("列表的结构、数据状态和例外只在选附完整且匹配时一起解释", () => {
  const sources = [
    "3. 列表带独立字段时分栏。",
    "2. 纯列表用正文滚动。",
    "4. 空列表仍可有字段。",
  ].map((text, i) => ({
    kind: "guide" as const,
    path: "docs/orders.md",
    line: [3, 2, 4][i],
    text,
  }));
  const linked = {
    kind: "variants" as const,
    text: "规则",
    sources: [2, 1, 3],
    cases: [2, 1, 3].map((id, i) => ({
      when: ["纯列表", "独立字段", "列表为空"][i],
      result: sources[id - 1].text.slice(3),
      sources: [id],
    })),
  };
  const facts = { relation: "partial" as const, linked, sources };
  const selected = new Set(relatedCitations(facts));
  expect(selected.size).toBe(3);
  expect(knowledgeBrief("原话", facts, selected)).toContain(
    "空列表描述数据状态",
  );
  expect(
    knowledgeBrief(
      "原话",
      { ...facts, linked: { ...linked, cases: [...linked.cases].reverse() } },
      selected,
    ),
  ).not.toContain("空列表描述数据状态");
  selected.delete(citationId(sources[2]));
  expect(knowledgeBrief("原话", facts, selected)).not.toMatch(
    /空列表|数据状态|列表为空/,
  );
  expect(
    knowledgeBrief("原话", { ...facts, relation: "paused" }, selected),
  ).toBeNull();
});

test("侧栏开关与设备状态同时有据才会跨设备比较，传值不代表可见", () => {
  const sources = [
    "const count = read ? 0 : total;",
    "{open || !isMobile ? (",
    "<First x={count} />",
    "<Second y={count} />",
    "const { isMobile, open } = useSidebar();",
  ].map((text, i) => ({
    kind: "code" as const,
    path: "src/Test.tsx",
    line: i + 1,
    text,
  }));
  const cases = ["Second.y", "First.x", "First.x", "First.x"].map(
    (name, i) => ({
      when: `isMobile=${i < 2}, open=${i % 2 === 1}`,
      result: name + " 使用 count",
      sources: [2, 3, 4, 5],
    }),
  );
  cases.push({ when: "已读", result: "count = 0", sources: [1] });
  const facts = {
    relation: "supported" as const,
    linked: {
      kind: "branches" as const,
      text: "",
      sources: [1, 2, 3, 4, 5],
      cases,
    },
    sources,
  };
  const selected = new Set(relatedCitations(facts));
  const full = knowledgeBrief("原话", facts, selected);
  expect(full).toContain(
    "同为折叠 → 手机 Second.y 使用 count，桌面 First.x 使用 count",
  );
  expect(full).toContain("不能证明屏幕实际显示");
  expect(full).toContain(
    "反查 First.x 使用 count ← 仅有 3 种可能（手机展开、桌面折叠、桌面展开）",
  );
  expect(full).toContain(
    "反查 Second.y 使用 count ← 仅有 1 种可能（手机折叠）",
  );
  expect(full!.indexOf("反查")).toBeGreaterThan(full!.indexOf("【逐条原文】"));
  cases.reverse();
  expect(knowledgeBrief("原话", facts, selected)).toContain(
    "同为折叠 → 手机 Second.y 使用 count，桌面 First.x 使用 count",
  );
  expect(knowledgeBrief("原话", facts, selected)).toContain(
    "3 种可能（手机展开、桌面折叠、桌面展开）",
  );
  selected.delete(citationId(sources[4]));
  expect(knowledgeBrief("原话", facts, selected)).not.toMatch(
    /同为折叠|手机|桌面|反查/,
  );
});

test("缺少设备状态来源时不带入依赖它的例外", () => {
  const sources = [
    "const amount = seen ? 0 : fee;",
    "{!compact && !open ? (",
    "<Small x={amount} />",
    "<Large x={amount} />",
    "const { compact, open } = usePrefs();",
  ].map((text, i) => ({
    text,
    kind: "code" as const,
    path: "src/Demo.tsx",
    line: i + 1,
  }));
  const facts = {
    relation: "partial" as const,
    sources,
    linked: {
      kind: "branches" as const,
      text: "",
      sources: [1, 2, 3, 4, 5],
      cases: [
        {
          when: "小屏（无论是否展开）",
          result: "Large.x 使用 amount",
          sources: [2, 3, 4, 5],
        },
        { when: "seen 为真", result: "amount = 0", sources: [1] },
      ],
    },
  };
  const selected = new Set(sources.map(citationId));
  expect(knowledgeBrief("原话", facts, selected)).toContain(
    "小屏（无论是否展开）",
  );
  selected.delete(citationId(sources[4]));
  const part = knowledgeBrief("原话", facts, selected);
  expect(part).toContain("seen 为真 → amount = 0");
  expect(part).not.toMatch(/小屏|usePrefs/);
});

test("分支两侧和条件同时选附时标明取反关系，不补入未选中的代码", () => {
  const sources = [
    "<Expanded amount={cost} />",
    "const cost = paid ? 0 : fee;",
    "<Collapsed count={cost} />",
    "{!open ? (",
  ].map((text, i) => ({
    text,
    path: "src/Billing.tsx",
    line: [27, 12, 25, 24][i],
    kind: "code" as const,
  }));
  const facts = {
    relation: "partial" as const,
    sources,
    linked: {
      kind: "branches" as const,
      text: "本地说明",
      sources: [2, 4, 3, 1],
    },
    finding: "未选中的解释",
  };
  const selected = new Set(sources.map(citationId));
  selected.delete(citationId(sources[1]));
  const brief = knowledgeBrief("原话", facts, selected);
  expect(brief).toMatch(/当 !open 成立时.*Collapsed/);
  expect(brief).toMatch(/当 !open 不成立时.*Expanded/);
  expect(brief).not.toMatch(/paid|本地说明|未选中的解释/);
  selected.delete(citationId(sources[3]));
  expect(knowledgeBrief("原话", facts, selected)).not.toContain("open");
  expect(
    knowledgeBrief("原话", { ...facts, relation: "paused" }, selected),
  ).toBeNull();
});

test("逐项复核条件所需的原文，局部选附不泄露其他规则或例外", () => {
  const sources = [
    "const due = paid ? 0 : fee;",
    "{!open ? (",
    "<Mini x={due}/>",
    "<Full x={due}/>",
    "含税显示，除非已退款。",
  ].map((text, i) => ({
    text,
    path: i === 4 ? "billing.md" : "Billing.tsx",
    line: i + 1,
    kind: i === 4 ? ("guide" as const) : ("code" as const),
  }));
  const facts = {
    relation: "partial" as const,
    sources,
    linked: {
      kind: "branches" as const,
      text: "未选解释",
      sources: [1, 2, 3, 4],
      cases: [
        { when: "open 为假", result: "Mini.x 使用 due", sources: [2, 3, 4] },
        { when: "paid 为真", result: "due = 0", sources: [1] },
      ],
    },
    exceptions: [
      { text: "除非已退款", source: 5 },
      { text: "伪造的例外", source: 5 },
    ],
  };
  const selected = new Set(sources.map(citationId));
  const full = knowledgeBrief("原话", facts, selected);
  expect(full).toContain("open 为假 → Mini.x 使用 due");
  expect(full).toContain("paid 为真 → due = 0");
  expect(full).toContain("例外或限制");
  expect(full).not.toContain("伪造");
  selected.delete(citationId(sources[4]));
  selected.delete(citationId(sources[3]));
  expect(knowledgeBrief("原话", facts, selected)).not.toMatch(
    /退款|open 为假|Full/,
  );
  expect(
    knowledgeBrief("原话", { ...facts, relation: "stale" }, selected),
  ).toBeNull();
});

test("相近知识先显示为一个主题，点开后逐条核对，搜索仍可直达原条目", async ({
  page,
}) => {
  await page.goto(
    "/tests/frontend/task-memory.html?restart&history&topics&status=uncertain&priority&section",
  );
  await page.getByRole("button", { name: "项目知识", exact: true }).click();
  const rows = page.locator("tbody tr");
  await expect(rows).toHaveCount(1);
  await expect(rows.first()).toContainText("账单与结算");
  await rows.getByRole("button", { name: "查看 2 项" }).click();
  await expect(rows).toHaveCount(2);
  await expect(rows.first()).toContainText("较早的依据");
  await page.getByRole("button", { name: "返回主题列表" }).click();
  await expect(rows).toHaveCount(1);
  await page.getByLabel("搜索项目记忆").fill("账单");
  await expect(rows).toHaveCount(2);
  await expect(
    rows.first().getByRole("button", { name: "查看详情" }),
  ).toBeVisible();
});

test("历史归纳显示处理进度、适用条件和使用范围，失效来源不显示摘要", async ({
  page,
}) => {
  const path =
    "/tests/frontend/task-memory.html?restart&history&topics&status=uncertain";
  await page.goto(path);
  await expect(page.getByText("本次沿用已整理的 12 轮对话")).toHaveCount(0);
  await page.getByRole("button", { name: "整理记录" }).click();
  await expect(page.getByText("本次沿用已整理的 12 轮对话")).toBeVisible();
  await expect(page.getByText("本次归并到已有知识 2 次")).toBeVisible();
  await expect(page.getByText(/已整理 6\/8 个主会话/)).toContainText(
    "2 个待恢复",
  );
  await expect(page.getByText(/文件变动后复核 1 次/)).toBeVisible();
  const row = page.locator("tbody tr").first();
  await expect(row).toContainText("跨日导出按结算时区切分");
  await expect(row).toContainText("确认前不会自动带入");
  await expect(row).toContainText("最近原话 · 原话");
  await page.getByRole("button", { name: "项目知识" }).click();
  await page.getByRole("button", { name: "历史归纳 1" }).click();
  await expect(row.getByRole("button", { name: "查看详情" })).toBeVisible();
  await row.getByRole("button", { name: "查看详情" }).click();
  await expect(page.getByLabel("历史归纳", { exact: true })).toContainText(
    "跨日导出按结算时区切分",
  );
  await page.getByRole("button", { name: "选择要记住的原话" }).click();
  await expect(
    page.getByRole("heading", { name: /已选 2 \/ 32 条/ }),
  ).toBeVisible();
  await expect(page.locator("textarea").first()).toHaveValue("只用 CSV");
  await page.goto(path + "&question");
  await expect(row).toContainText("含未定问题");
  await expect(row).not.toContainText("跨日导出");
  await page.goto(path + "&unverified");
  await expect(row).toContainText("来源无法核对");
  await expect(row).not.toContainText("跨日导出");
});

test("已解析的两侧分支直接展示，不再并列可能说反的自由解读", async ({
  page,
}) => {
  await page.goto(
    "/tests/frontend/task-memory.html?restart&history&topics&status=uncertain&branchFact",
  );
  const row = page.locator("tbody tr").first();
  await expect(row).toContainText("已锁定 → 仅查看");
  await expect(row).toContainText("未锁定 → 允许编辑");
  await row.getByRole("button", { name: "查看详情" }).click();
  const panel = page.getByLabel("项目事实核验");
  await expect(panel).toContainText("已锁定 → 仅查看");
  await expect(panel).not.toContainText("锁定时显示编辑按钮");
  await expect(panel).not.toContainText("查看模型解读");
});

test("知识视图区分待确认的规则、带证据的条件和例外、原话中的历史变更", async ({
  page,
}) => {
  await page.goto(
    "/tests/frontend/task-memory.html?restart&history&topics&status=uncertain&fact&amended",
  );
  const row = page.locator("tbody tr").first();
  await expect(row).toContainText("模型解读 · 规范要求保留时区");
  await expect(row).toContainText("适用条件 · 仅按结算日切分跨日账单");
  await expect(row).toContainText("例外 · 已锁定账单不再切分");
  await row.getByRole("button", { name: "查看详情" }).click();
  await expect(page.getByText(/尚未确认，不会自动带入对话/)).toBeVisible();
  const panel = page.getByLabel("项目事实核验");
  await expect(panel).toContainText("已锁定账单不再切分〔2〕");
  const history = page.getByLabel("历史变更", { exact: true });
  await expect(history).toContainText("此前 · 只用 CSV");
  await expect(history).toContainText("后来 · 改为 JSON");
  await expect(page.getByLabel("交接预览")).not.toContainText(
    "已锁定账单不再切分",
  );
});

test("历史整理单独授权，中断时说明保留进度和计费范围", async ({ page }) => {
  await page.goto(
    "/tests/frontend/task-memory.html?restart&history&topics&interrupted",
  );
  await expect(page.getByText(/历史整理已中断/)).toContainText("可能再次计费");
  await page.getByRole("button", { name: "调整授权" }).click();
  const history = page.getByRole("checkbox", { name: "分批整理已有会话" });
  await expect(history).not.toBeChecked();
  const projectFiles = page.getByRole("checkbox", {
    name: "用当前项目的代码和文档核验历史记忆",
  });
  await expect(projectFiles).toHaveCount(0);
  const unreviewed = page.getByRole("checkbox", {
    name: "允许带入尚未确认的自动记忆",
  });
  await unreviewed.click();
  await history.click();
  await expect(unreviewed).not.toBeChecked();
  await expect(unreviewed).toBeDisabled();
  await expect(page.getByText(/每批最多 10/)).toBeVisible();
  await expect(projectFiles).not.toBeChecked();
  await expect(page.getByText(/变化后自动复核相关主题/)).toBeVisible();
  await projectFiles.click();
  await history.click();
  await history.click();
  await expect(projectFiles).not.toBeChecked();
});

test("项目核验分开显示依据与推断，工作树变化后隐藏旧结论", async ({ page }) => {
  const base =
    "/tests/frontend/task-memory.html?restart&history&topics&status=uncertain";
  for (const flag of ["fact", "staleFact"]) {
    await page.goto(base + "&" + flag);
    await page
      .locator("tbody tr")
      .first()
      .getByRole("button", { name: "查看详情" })
      .click();
    const panel = page.getByLabel("项目事实核验");
    if (flag === "fact") {
      await expect(panel).toContainText("部分有文件依据");
      await panel.getByText(/同节补充规则/).click();
      await expect(panel.getByText("除非账单已锁定。")).toBeVisible();
      await panel.getByText(/docs\/billing.md#L28/).click();
      await expect(panel.getByText("账单按结算时区切分。")).toBeVisible();
      await expect(page.getByLabel("交接预览")).not.toContainText(
        "尚无跨日测试结果",
      );
    } else {
      await expect(panel).toContainText("原结论已隐藏");
      await expect(panel).not.toContainText("结算时区");
    }
  }
});

test("历史知识保留用户限定，复制只带选中原文，授权或文件改变时拒绝旧内容", async ({
  page,
  context,
}) => {
  await context.grantPermissions(["clipboard-read", "clipboard-write"]);
  for (const stale of [false, true]) {
    await page.goto(
      "/tests/frontend/task-memory.html?restart&history&topics&status=uncertain&fact&linked" +
        (stale ? "&changeOnCopy" : ""),
    );
    const row = page.locator("tbody tr").first();
    await expect(row).toContainText("不是把旧数据搬过来");
    await row.getByRole("button", { name: "查看详情" }).click();
    const panel = page.getByLabel("项目事实核验");
    await expect(panel).toContainText(
      "同一指南 · 账单按结算时区切分。除非账单已锁定。〔1、2〕",
    );
    const preview = page.getByLabel("交接预览");
    await expect(preview).not.toContainText("billing.md");
    await expect(
      panel.getByText("规范要求保留时区，尚无跨日测试结果。"),
    ).not.toBeVisible();
    await panel.getByText("查看模型解读").click();
    await expect(
      panel.getByText("规范要求保留时区，尚无跨日测试结果。"),
    ).toBeVisible();
    const option = panel.getByRole("checkbox", { name: "附到交接 · 依据 1" });
    await expect(option).not.toBeChecked();
    await panel.getByRole("button", { name: /附上全部依据/ }).click();
    await expect(option).toBeChecked();
    await expect(preview).toContainText("billing.md#L29");
    await panel.getByRole("button", { name: "取消附上全部依据" }).click();
    await expect(option).not.toBeChecked();
    await option.click();
    await expect(preview).toContainText(
      "docs/billing.md#L28 · 账单按结算时区切分。",
    );
    await expect(preview).not.toContainText("#L29");
    await expect(preview).not.toContainText("尚无跨日测试结果");
    await page.evaluate(() => navigator.clipboard.writeText("previous"));
    await page.getByRole("button", { name: "复制交接摘要" }).click();
    if (stale) {
      await expect(page.getByRole("alert").first()).toBeVisible();
      expect(await page.evaluate(() => navigator.clipboard.readText())).toBe(
        "previous",
      );
    } else {
      await expect(page.getByText("已复制交接摘要。")).toBeVisible();
      expect(await page.evaluate(() => navigator.clipboard.readText())).toBe(
        await preview.locator("p").last().textContent(),
      );
    }
  }
});

test("模型回复无效时只展示本地关联原文，不能把原文升级成模型结论", async ({
  page,
}) => {
  await page.goto(
    "/tests/frontend/task-memory.html?restart&history&topics&status=uncertain&invalidLinked",
  );
  const row = page.locator("tbody tr").first();
  await expect(row).not.toContainText("模型解读");
  await row.getByRole("button", { name: "查看详情" }).click();
  const panel = page.getByLabel("项目事实核验");
  await expect(panel).toContainText("核验回复未通过检查");
  await expect(panel).not.toContainText("模型解读");
  const preview = page.getByLabel("交接预览");
  await expect(preview).not.toContainText("tax.md");
  await panel.getByRole("checkbox", { name: "附到交接 · 依据 2" }).click();
  await expect(preview).toContainText("模型未给出有效判断");
  await expect(preview).toContainText("税区与币种分别核对。");
  await expect(preview).not.toContainText("tax.md#L12");
});

test("项目依据只经勾选附到交接材料，保留原文和位置", async ({ page }) => {
  await page.goto("/tests/frontend/task-memory.html?progress&review&fact");
  await page.getByRole("button", { name: "准备交接" }).click();
  const panel = page.getByLabel("交接预览");
  const source = panel.getByRole("checkbox", { name: /账单按结算时区/ });
  await expect(source).not.toBeChecked();
  await expect(panel).not.toContainText("非执行结果");
  await source.click();
  await expect(panel).toContainText(
    "规范文档，非执行结果） · docs/billing.md#L28 · 账单按结算时区切分。",
  );
  await expect(panel).not.toContainText("尚无跨日测试结果");
});

test("列表轮询期间，长会话原文读取可以完成", async ({ page }) => {
  await page.clock.install();
  await page.goto("/tests/frontend/task-memory.html?progress&review&slow");
  await expect(page.locator("body")).toHaveAttribute("data-highlights", "1");
  await page.clock.fastForward(10100);
  await page.clock.fastForward(3000);
  const todo = page.getByLabel("接着做");
  await expect(todo).toContainText("下一步补跨日测试");
  await expect(todo).not.toContainText("下一步 · 下一步");
  await expect(todo).not.toContainText("完成情况待验证");
  await expect(page.locator("body")).toHaveAttribute("data-highlights", "1");
});

test("第一次打开只有一个空状态，录入入口可用，未授权不会自动处理", async ({
  page,
}) => {
  await page.goto("/tests/frontend/task-memory.html");
  const start = page.getByRole("region", { name: "开始使用" });
  await expect(start.getByText("记下项目约定和任务进展")).toBeVisible();
  await expect(page.getByText("自动记忆未开启")).toBeVisible();
  await expect(page.getByRole("heading", { name: "最近引用" })).toHaveCount(0);
  await expect(page.getByLabel("接着做")).toHaveCount(0);
  await start.getByRole("button", { name: "从会话添加" }).click();
  await expect(page.getByRole("button", { name: "取消整理" })).toBeVisible();
});

test("优先打开已整理项目，保留手动选择，会话入口和已移除项目不会串项目", async ({
  page,
}) => {
  const url =
    "/tests/frontend/task-memory.html?restart&history&topics&otherFirst";
  await page.goto(url);
  const project = page.getByRole("combobox", { name: "记忆项目" });
  await expect(project).toHaveValue("Demo");
  await page.getByRole("button", { name: "展开记忆项目" }).click();
  await page.getByRole("option", { name: "Other", exact: true }).click();
  await expect(project).toHaveValue("Other");
  await page.reload();
  await expect(project).toHaveValue("Other");
  await page.goto(url + "&from=claude");
  await expect(page.getByRole("link", { name: "返回原会话" })).toBeVisible();
  await expect(project).toHaveCount(0);
  await page.goto(url);
  await expect(project).toHaveValue("Other");
  await page.goto("/tests/frontend/task-memory.html?restart&history&topics");
  await expect(project).toHaveValue("Demo");
});

test("单次要求留在工作历史，没有明确待办时不推荐接手", async ({ page }) => {
  await page.goto("/tests/frontend/task-memory.html?review&reason=taskOnly");
  await expect(page.getByText("还没有可复用的约定。")).toBeVisible();
  await expect(page.getByLabel("接着做")).toHaveCount(0);
  await expect(page.getByRole("button", { name: "准备交接" })).toHaveCount(0);
  await page.getByRole("button", { name: "查看 1 条工作历史" }).click();
  await expect(page.locator("tbody tr").first()).toContainText("仅限原任务");
  await page.getByRole("button", { name: "查看详情" }).click();
  await expect(page.getByText(/这项要求仅限原任务/)).toBeVisible();
  await expect(page.getByRole("button", { name: "确认并记住" })).toHaveCount(0);
});

test("工具证据有原文，版本变化后禁止复制旧交接", async ({ page, context }) => {
  await context.grantPermissions(["clipboard-read", "clipboard-write"]);
  await page.goto(
    "/tests/frontend/task-memory.html?progress&review&changed&tools",
  );
  await page.getByRole("button", { name: "准备交接" }).click();
  await expect(page.getByRole("link", { name: "查看原文" })).toHaveAttribute(
    "href",
    "#/sessions/claude?anchor=check",
  );
  await page.getByRole("checkbox", { name: /cargo test/ }).click();
  await page.getByRole("button", { name: "复制给 OpenCode" }).click();
  await expect(page.getByLabel("交接预览")).toContainText("未复制");
});

test("项目约定展示多个字段，自动进展不冒充长期决定", async ({ page }) => {
  await page.goto("/tests/frontend/task-memory.html?status=applied&multi");
  const first = page.locator("tbody tr").first();
  await expect(first).toContainText("默认导出 CSV");
  await expect(first).toContainText("按上海时区结算");
  await page.goto("/tests/frontend/task-memory.html?review&progress");
  await page.getByRole("button", { name: "工作历史" }).click();
  await page.getByRole("button", { name: "任务进展 1" }).click();
  await expect(first).not.toContainText("下一步 · 下一步");
  await expect(first).toContainText("下一步补跨日测试");
  await expect(first).toContainText("可手动交接");
  await expect(first).not.toContainText("待确认");
  await first.getByRole("button", { name: "查看详情" }).click();
  await expect(page.getByText(/仅在授权后继续此任务时使用/)).toBeVisible();
  await expect(page.getByText(/确认后会长期保留/)).toHaveCount(0);
});

test("交接只复制用户选中的指南，引用记录可追溯到收到记忆的会话", async ({
  page,
  context,
}) => {
  await context.grantPermissions(["clipboard-read", "clipboard-write"]);
  await page.goto("/tests/frontend/task-memory.html?review&progress&handoff");
  const button = (name: string) =>
    page.getByRole("button", { name, exact: true });
  await expect(page.getByText("仓库约定")).toHaveCount(0);
  await button("读取本地指南").click();
  await expect(page.getByLabel("仓库指南")).toContainText("AGENTS.md");
  await button("准备交接").click();
  const panel = page.getByLabel("交接预览");
  await expect(panel).toContainText("下一步补跨日测试");
  const copy = button("复制给 OpenCode");
  await copy.click();
  await expect(panel).toContainText("已复制");
  expect(
    await page.evaluate(() => navigator.clipboard.readText()),
  ).not.toContain("AGENTS.md");
  await panel.getByRole("checkbox").click();
  await button("Claude Code").click();
  await button("复制给 Claude Code").click();
  await expect(panel).toContainText("已复制");
  expect(await page.evaluate(() => navigator.clipboard.readText())).toContain(
    "AGENTS.md#L8",
  );
  await button("引用记录").click();
  await expect(page.getByLabel("实际引用")).toContainText("附带了之前的进展");
  await expect(page.getByRole("link", { name: "账单验收" })).toHaveAttribute(
    "href",
    "#/task-memory?from=opencode",
  );
});
test("启动先显示本地约定，后台完成后自动切换到已核对的内容", async ({
  page,
}) => {
  await page.clock.install();
  await page.goto("/tests/frontend/task-memory.html?startup&status=applied");
  const local = page.getByRole("region", { name: "本地记忆" });
  await expect(local).toContainText("上次保存的格式");
  await expect(page.getByRole("combobox", { name: "记忆项目" })).toHaveValue(
    "Demo",
  );
  await expect(page.getByText("相关时自动使用")).toHaveCount(0);
  await page.clock.fastForward(1500);
  await expect(local).toHaveCount(0);
  await expect(page.getByText(/改为 JSON/).first()).toBeVisible();
});

test("恢复自动使用时刷新项目事实，进展不会被加载提示替换", async ({ page }) => {
  await page.clock.install();
  await page.goto(
    "/tests/frontend/task-memory.html?startup&status=applied&restart&resumeStartup",
  );
  const local = page.getByRole("region", { name: "本地记忆" });
  await expect(local).toBeVisible();
  await page.clock.fastForward(1200);
  await expect(page.getByText("正在恢复自动记忆")).toBeVisible();
  await expect(page.getByText(/改为 JSON/).first()).toBeVisible();
  await page.clock.fastForward(1200);
  await expect(local).toContainText("上次保存的格式");
  await expect(page.getByText("正在读取项目记忆…")).toHaveCount(0);
  await page.clock.fastForward(3000);
  await expect(local).toHaveCount(0);
  await expect(page.getByText(/改为 JSON/).first()).toBeVisible();
});

test("启动后窗口不可见也能完成已经开始的记忆读取", async ({ page }) => {
  await page.clock.install();
  await page.addInitScript(() =>
    Object.defineProperty(document, "visibilityState", { value: "hidden" }),
  );
  await page.goto("/tests/frontend/task-memory.html?startup&status=applied");
  await expect(page.getByText("上次保存的格式")).toBeVisible();
  await page.clock.fastForward(1200);
  await expect(page.getByText(/改为 JSON/).first()).toBeVisible();
  await expect(page.getByText("上次保存的格式")).toHaveCount(0);
});

for (const read of ["list", "highlights"]) {
  test(`概览 ${read} 读取超时，重新核对后继续显示本地记忆直到补齐`, async ({
    page,
  }) => {
    await page.clock.install();
    await page.goto(
      `/tests/frontend/task-memory.html?startup&status=applied&timeOut=${read}`,
    );
    const local = page.getByText("上次保存的格式");
    await expect(local).toBeVisible();
    await page.clock.fastForward(1200);
    await expect(page.locator("body")).toHaveAttribute(
      "data-read-attempts",
      "2",
    );
    await expect(local).toBeVisible();
    await page.clock.fastForward(1300);
    await expect(page.getByText(/改为 JSON/).first()).toBeVisible();
    await expect(local).toHaveCount(0);
  });
}
test("超时后授权失效不再读取，连续超时只补读一次", async ({ page }) => {
  await page.clock.install();
  for (const lost of [true, false]) {
    await page.goto(
      "/tests/frontend/task-memory.html?startup&status=applied&timeOut=list&" +
        (lost ? "accessLost" : "permanent"),
    );
    await expect(page.getByText("上次保存的格式")).toBeVisible();
    await page.clock.fastForward(1200);
    await expect(
      page.getByText(lost ? /来源已撤权/ : /本地读取超时/),
    ).toBeVisible();
    await expect(page.locator("body")).toHaveAttribute(
      "data-read-attempts",
      lost ? "1" : "2",
    );
    await expect(page.getByText("上次保存的格式")).toHaveCount(0);
  }
});

test("启动更新遇到撤权，必须移除本地预览", async ({ page }) => {
  await page.clock.install();
  await page.goto("/tests/frontend/task-memory.html?startup&revoked");
  await expect(page.getByText("上次保存的格式")).toBeVisible();
  await page.clock.fastForward(1500);
  await expect(page.getByText(/来源已撤权/)).toBeVisible();
  await expect(page.getByText("上次保存的格式")).toHaveCount(0);
});

test("概览优先显示当前约定，按页读取，待确认和历史仍能单独核对", async ({
  page,
}) => {
  await page.goto(
    "/tests/frontend/task-memory.html?status=conflict&partial&many",
  );
  const button = (name: string) =>
    page.getByRole("button", { name, exact: true });
  await expect(button("设置自动记忆")).toHaveAttribute(
    "aria-expanded",
    "false",
  );
  await expect(button("自动整理并用于对话")).toHaveCount(0);
  const first = page.locator("tbody tr").first();
  await expect(first).toContainText("约定 note0");
  await expect(page.getByText(/改为 JSON/)).toHaveCount(0);
  await expect(page.getByText("过期约定")).toHaveCount(0);
  await expect(page.getByLabel("接着做")).toContainText("补充时区边界测试");
  await button("项目知识").click();
  await button("当前约定 11").click();
  await button("下一页").click();
  await expect(first).toContainText("约定 note10");
  await button("等你确认 1").click();
  await expect(first).toContainText("原格式 CSV");
  await expect(first).toContainText("改为 JSON");
  await expect(first).toContainText("确认前不会自动带入");
  await expect(first).toContainText("可只更新变更字段");
  await expect(page.getByText("过期约定")).toHaveCount(0);
  await button("工作历史").click();
  await button("任务进展 1").click();
  await expect(first).toContainText("补充时区边界测试");
  await button("历史 1").click();
  await expect(first).toContainText("过期约定");
  await button("项目知识").click();
  await button("当前约定 11").click();
  await expect(first).toContainText("约定 note0");
  await expect(page.getByText(/原格式 CSV/)).toHaveCount(0);
  await button("等你确认 1").click();
  await button("查看建议").click();
  await expect(page.getByLabel("核对新旧决定")).toContainText("原决定仍保留");
});

test("长期偏好按项目展示，历史内容说明退出使用的原因", async ({ page }) => {
  const button = (name: string) =>
    page.getByRole("button", { name, exact: true });
  await page.goto("/tests/frontend/task-memory.html?status=applied&habit&many");
  await button("项目知识").click();
  await button("长期偏好 1").click();
  await expect(page.getByText(/临时要求不会保存为偏好/)).toBeVisible();
  await expect(page.locator("tbody tr")).toHaveCount(1);
  await button("当前约定 11").click();
  await expect(page.locator("tbody tr").first()).toContainText("约定 note0");
  for (const [params, reason] of [
    ["status=applied&expired&reason=completed", "已完成"],
    ["status=applied&expired&reason=temporary", "仅当次有效"],
    ["status=applied&expired&reason=obsolete", "已失效"],
    ["status=withdrawn&reason=superseded", "已被替代"],
  ]) {
    await page.goto("/tests/frontend/task-memory.html?" + params);
    await button("工作历史").click();
    await button("历史 1").click();
    await expect(page.locator("tbody tr").first()).toContainText(reason);
    await button("查看详情").click();
    await expect(page.getByText(new RegExp(reason + "[，。]"))).toBeVisible();
  }
});

test("来源失效和批量读取错误时不展示新旧摘要", async ({ page }) => {
  for (const [flag, note] of [
    ["unverified", "来源无法核对"],
    ["failed", "版本已变化"],
  ]) {
    await page.goto("/tests/frontend/task-memory.html?status=conflict&" + flag);
    await page.getByRole("button", { name: "待确认 1" }).click();
    await expect(page.getByText(new RegExp(note))).toBeVisible();
    await expect(page.getByText(/原格式 CSV|改为 JSON/)).toHaveCount(0);
  }
});

test("重排模型失败不影响手动整理，重试后自动显示进度和就绪状态", async ({
  page,
}) => {
  await page.goto("/tests/frontend/task-memory.html?modelFailure");
  const reason = page.getByText(/BGE 未就绪.*E5 语义检索仍可用/);
  const summary = page.getByText("搜索功能受限");
  await expect(summary).toBeVisible();
  await expect(reason).toBeHidden();
  await summary.click();
  await expect(reason).toBeVisible();
  await expect(
    page.getByRole("button", { name: "从会话添加", exact: true }),
  ).toBeEnabled();
  const retry = page.getByRole("button", { name: "重试准备模型" });
  await retry.click();
  await expect(page.getByText(/正在下载 BGE · 10.0 \/ 573.6 MB/)).toBeVisible();
  await expect(retry).toHaveCount(0);
  await expect(page.getByText("本机语义检索已就绪")).toBeVisible();
});

test("会话带出项目和已绑定的 Agent，一次授权启用明确决定自动记忆", async ({
  page,
}) => {
  await page.goto("/tests/frontend/task-memory.html?from=claude");
  await expect(page.getByLabel("本次会话")).toContainText("初始需求");
  await page.getByRole("button", { name: "设置自动记忆" }).click();
  await expect(page.getByText(/参与整理.*Claude.*OpenCode/)).toBeVisible();
  await expect(page.getByText(/模型服务.*a.example.*b.example/)).toBeVisible();
  await page.getByRole("button", { name: "自动整理并用于对话" }).click();
  await expect(
    page.getByRole("heading", { name: /已开启自动整理.*Claude.*OpenCode/ }),
  ).toBeVisible();
  await expect(
    page.getByText(/明确决定自动记住，其他建议等你核对/),
  ).toBeVisible();
  await expect(page.getByText(/还没有通过对话修改记忆/)).toBeVisible();
  await page.getByRole("button", { name: "设为临时会话" }).click();
  await page.getByRole("button", { name: "确认设为临时" }).click();
  await expect(page.getByLabel("本次会话")).toContainText("临时会话 ·");
  await expect(page.getByLabel("项目记忆设置")).toHaveCount(0);
  await expect(page.getByLabel("记忆分类")).toHaveCount(0);
  await expect(
    page.getByRole("button", { name: "从本次对话添加" }),
  ).toBeDisabled();
  await expect(page.getByRole("link", { name: "返回原会话" })).toHaveAttribute(
    "href",
    "#/sessions/claude",
  );
});
test("不猜测同等匹配服务，只有整理权限时不允许注入", async ({ page }) => {
  await page.goto("/tests/frontend/task-memory.html?ambiguous");
  await page.getByRole("button", { name: "设置自动记忆" }).click();
  await expect(
    page.getByRole("button", { name: "展开选择已有服务" }),
  ).toBeVisible();
  await expect(
    page.getByRole("button", { name: "自动整理并用于对话" }),
  ).toHaveCount(0);
  await page.goto("/tests/frontend/task-memory.html?offline");
  await page.getByRole("button", { name: "设置自动记忆" }).click();
  await expect(page.getByText(/暂无可用模型服务/)).toBeVisible();
  await expect(page.getByRole("button", { name: "从会话添加" })).toBeEnabled();
  await page.goto("/tests/frontend/task-memory.html?only");
  await page.getByRole("button", { name: "设置自动记忆" }).click();
  await page.getByRole("button", { name: "仅自动整理" }).click();
  await expect(page.getByText(/仅自动整理 · 不会自动带入对话/)).toBeVisible();
});
test("项目授权可选重启后继续，暂停后不再默认续用", async ({ page }) => {
  await page.goto("/tests/frontend/task-memory.html?restart&standby&only");
  const panel = page.getByLabel("项目记忆设置");
  await panel.getByText("按原设置恢复", { exact: true }).click();
  const keep = panel.getByRole("checkbox", {
    name: "重启后继续此项目的自动记忆",
  });
  await expect(keep).not.toBeChecked();
  await keep.click();
  await panel.getByRole("button", { name: "确认按原设置恢复" }).click();
  await expect(panel.getByText("重启后继续", { exact: true })).toBeVisible();
  await expect(panel).toContainText("仅自动整理");
  await panel.getByRole("button", { name: "管理自动记忆" }).click();
  await panel.getByRole("button", { name: "暂停", exact: true }).click();
  await expect(panel).toContainText("已暂停");
  await panel.getByText("按原设置恢复", { exact: true }).click();
  await expect(keep).not.toBeChecked();
});

test("重启恢复期间不重复索要授权，仍可立即暂停", async ({ page }) => {
  await page.goto("/tests/frontend/task-memory.html?restart&restoring");
  const panel = page.getByLabel("项目记忆设置");
  await expect(panel.getByRole("status")).toHaveText("正在恢复自动记忆");
  await expect(panel).not.toContainText("重新授权");
  await expect(panel).not.toContainText("按原设置恢复");
  await panel.getByRole("button", { name: "暂停", exact: true }).click();
  await expect(panel).toContainText("已暂停");
  await expect(panel).not.toContainText("正在恢复");
});

test("单次授权重启后明确确认才恢复，不加入新 Agent 或增加对话权限", async ({
  page,
}) => {
  const panel = page.getByLabel("项目记忆设置");
  for (const flag of ["standby&only", "deferred&ambiguous"]) {
    await page.goto("/tests/frontend/task-memory.html?restart&" + flag);
    await expect(panel).toContainText("已暂停");
    await panel.getByText("按原设置恢复", { exact: true }).click();
    await expect(panel).toContainText("参与整理 · Claude");
    await expect(panel).not.toContainText("OpenCode");
    await expect(panel).not.toContainText("允许在对话中");
    await expect(page.getByText(/重排需要 macOS/)).toHaveCount(0);
    await panel.getByRole("button", { name: "确认按原设置恢复" }).click();
    await expect(panel).toContainText("仅本次运行");
    await expect(panel).toContainText(
      flag.includes("only")
        ? "仅自动整理 · 不会自动带入对话"
        : "匹配时可带入 Claude",
    );
    await expect(panel).not.toContainText("OpenCode");
  }
});

test("原服务版本、来源或历史授权需重新核对时不显示快捷恢复", async ({
  page,
}) => {
  const panel = page.getByLabel("项目记忆设置");
  for (const flag of ["newVersion", "history", "missing", "offline"]) {
    await page.goto("/tests/frontend/task-memory.html?restart&" + flag);
    await expect(
      panel.getByRole("button", { name: "确认按原设置恢复" }),
    ).toHaveCount(0);
    await panel.getByRole("button", { name: "调整授权" }).click();
    await expect(panel).toContainText("请重新核对");
    await expect(panel).toContainText(
      flag === "offline" ? "暂无可用模型服务" : "允许参与的 Agent",
    );
    await expect(panel).not.toContainText("自动整理并用于对话");
  }
});

test("从待确认建议到使用记录，回看原文并更正或忘记", async ({ page }) => {
  await page.goto("/tests/frontend/task-memory.html?from=claude&review");
  const click = (name: string) =>
    page.getByRole("button", { name, exact: true }).click();
  await click("待确认 1");
  await click("查看建议");
  await expect(page.locator('a[href*="opencode?anchor=ev2"]')).toBeVisible();
  await click("确认并记住");
  await expect(page.getByText(/已确认并记住/)).toBeVisible();
  await click("返回项目记忆");
  await expect(page.getByLabel("本次会话")).toContainText("改为 JSON");
  await click("这条记忆错了");
  await click("更正与补充");
  await page.getByLabel("核对记忆内容").fill("改为 XLSX");
  await click("确认保存");
  await expect(page.getByLabel("交接预览")).toHaveText("改为 XLSX");
  await click("返回项目记忆");
  await expect(page.getByLabel("本次会话")).not.toContainText("改为 JSON");
  await click("查看详情");
  await click("忘记此任务");
  await click("确认忘记");
  await expect(page.getByText(/此分类暂无记忆/)).toBeVisible();
});

for (const derive of [false, true]) {
  test(
    derive
      ? "核验与接收方都开启时授权带入项目推演"
      : "自动整理和注入分别授权，可在项目上暂停",
    async ({ page }) => {
      await page.goto(
        "/tests/frontend/task-memory.html" + (derive ? "?derive" : ""),
      );
      const button = (name: string) =>
        page.getByRole("button", { name, exact: true });

      async function choose(name: string, label: string) {
        await button("展开" + name).click();
        await page.getByRole("option", { name: new RegExp(label) }).click();
      }
      await choose("记忆项目", "Demo");
      await button("设置自动记忆").click();
      await button("高级设置").click();
      await expect(button("检查授权范围")).toBeDisabled();
      const boxes = page
        .getByRole("group", { name: "允许参与的 Agent" })
        .getByRole("checkbox");
      await boxes.nth(0).click();
      await boxes.nth(1).click();
      await choose("整理模型服务", "Local Model");
      await expect(button("检查授权范围")).toBeEnabled();
      await page
        .getByRole("checkbox", { name: "在其他对话中自动使用相关记忆" })
        .click();
      await expect(button("检查授权范围")).toBeDisabled();
      await choose("使用记忆的模型服务", "Local Model");
      await button("检查授权范围").click();
      await expect(page.getByRole("alert")).toContainText("产生费用");
      await expect(page.getByRole("alert")).toContainText("回退");
      await expect(page.getByRole("alert")).not.toContainText("本机按项目文件");
      await expect(
        page
          .getByRole("region", { name: "项目记忆设置" })
          .getByText(/动态路由.*a\.example.*b\.example/),
      ).toBeVisible();
      await button("返回修改").click();
      await expect(button("暂停")).toHaveCount(0);
      if (derive) {
        await page.getByRole("checkbox", { name: "分批整理已有会话" }).click();
        await page
          .getByRole("checkbox", { name: "用当前项目的代码和文档核验历史记忆" })
          .click();
      }
      await button("检查授权范围").click();
      if (derive)
        await expect(page.getByRole("alert")).toContainText("本机按项目文件");
      await button("确认授权并整理").click();
      await expect(page.getByText(/已整理 1 项自动记忆/)).toBeVisible();
      await expect(
        page.getByText(/同分支核验通过的规则可自动使用/),
      ).toHaveCount(derive ? 1 : 0);
      await expect(
        page.getByText(derive ? /只有冲突需要你决定/ : /只带入已确认的约定/),
      ).toBeVisible();
      await button("暂停").click();
      await expect(page.getByText(/已暂停该项目/)).toBeVisible();
      await expect(
        page.getByRole("heading", { name: /已暂停.*重新授权/ }),
      ).toBeVisible();
      await expect(button("暂停")).toHaveCount(0);
    },
  );
}

test("从会话补选其他 Agent，核对内容后仅保存选中的新决定", async ({ page }) => {
  await page.goto("/tests/frontend/task-memory.html?from=claude");
  const button = (name: string) =>
    page.getByRole("button", { name, exact: true });
  await button("从本次对话添加").click();
  await expect(button("重新选会话")).toBeVisible();
  await page.getByLabel("任务标题").fill("对账");
  await expect(button("确认保存")).toBeDisabled();
  await page.getByLabel("保留 请导出账单").click();
  const field = page.getByLabel("核对记忆内容").first();
  await field.fill("账单");
  await field.pressSequentially("2026");
  await expect(field).toHaveValue("账单2026");
  await button("重新选会话").click();
  await page.getByLabel("选择 格式更改").click();
  await expect(page.getByText(/已选 2 \/ 8/)).toBeVisible();
  await expect(page.getByText(/已选 0 \/ 2 项/)).toHaveCount(0);
  await button("选择要记住的内容").click();
  await expect(field).toHaveValue("账单2026");
  await page.getByLabel("保留 改为 JSON").click();
  await button("仅看已选").click();
  await expect(page.getByLabel("核对记忆内容")).toHaveCount(2);
  await button("确认保存").click();
  const preview = page.getByLabel("交接预览");
  await expect(preview).toBeHidden();
  await page.getByText("交接预览", { exact: true }).click();
  await expect(preview).toBeVisible();
  await expect(preview).toContainText("账单2026");
  await expect(preview).toContainText("改为 JSON");
  await expect(preview).not.toContainText("CSV");
  await expect(page.locator('a[href*="opencode?anchor=ev2"]')).toHaveCount(1);
  await page.context().grantPermissions(["clipboard-read", "clipboard-write"]);
  await button("复制交接摘要").click();
  await expect(page.getByText("已复制交接摘要。")).toBeVisible();
  await expect
    .poll(() => page.evaluate(() => navigator.clipboard.readText()))
    .toBe("账单2026\n改为 JSON");
  await page.getByText("只读 MCP 交接", { exact: true }).click();
  await button("授权并导出连接").click();
  await expect(button("授权并导出连接")).toBeEnabled();
  await expect(page.getByText(/连接文件已保存/)).toHaveCount(0);
  await button("忘记此任务").click();
  await button("取消").click();
  await expect(preview).toBeVisible();
  await button("忘记此任务").click();
  await button("确认忘记").click();
  await expect(button("从本次对话添加")).toBeVisible();
});

test("自动记住的决定可撤销和重新记住，未确认的建议不会冒充已采纳", async ({
  page,
}) => {
  const button = (name: string) =>
    page.getByRole("button", { name, exact: true });
  await page.goto("/tests/frontend/task-memory.html?status=applied");
  await expect(page.locator("tbody tr").first()).toContainText("已自动记住");
  await button("查看详情").click();
  await expect(button("确认并记住")).toHaveCount(0);
  await button("撤销记忆").click();
  await expect(
    page.getByText(/不会自动带入，也不会从这段原文再次整理/),
  ).toBeVisible();
  await button("重新记住").click();
  await expect(page.getByText(/已确认并记住/)).toBeVisible();
  await page.goto("/tests/frontend/task-memory.html?status=uncertain");
  await button("待确认 1").click();
  await button("查看建议").click();
  await expect(page.getByText(/确认前不会自动带入/)).toBeVisible();
});
test("新旧决定对比，保留原决定或明确替换已看到的版本", async ({ page }) => {
  const button = (name: string) =>
    page.getByRole("button", { name, exact: true });
  const open = async () => {
    await page.goto("/tests/frontend/task-memory.html?status=conflict");
    await button("待确认 1").click();
    await button("查看建议").click();
    const comparison = page.getByLabel("核对新旧决定");
    await expect(comparison).toContainText("原决定 · 账单导出 · 修订 3");
    await expect(comparison).toContainText("原格式 CSV");
    await expect(comparison).toContainText("新建议 · 账单导出");
    await expect(comparison).toContainText("改为 JSON");
  };
  await open();
  await button("保留原决定").click();
  await expect(page.getByText(/已保留原决定/)).toBeVisible();
  await open();
  await button("替换原决定").click();
  await expect(page.getByText(/已改用新决定/)).toBeVisible();
  await open();
  await button("更正与补充").click();
  await expect(page.getByText(/保存后会撤销/)).toBeVisible();
  await button("保存并替换原决定").click();
  await expect(page.getByText(/已保存到本机/)).toBeVisible();
});

test("部分更新先预览保留字段，沿用原文，格式偏好不会替用户改值", async ({
  page,
}) => {
  const button = (name: string) =>
    page.getByRole("button", { name, exact: true });
  await page.goto(
    "/tests/frontend/task-memory.html?status=conflict&partial&preference",
  );
  await button("待确认 1").click();
  await button("查看建议").click();
  await expect(page.getByText(/2 项任务的格式更正为 XLSX/)).toBeVisible();
  await expect(page.getByText(/将保留「批次代号为 TM-17」/)).toBeVisible();
  await expect(button("整条替换")).toBeVisible();
  await button("只更新变更字段").click();
  await expect(page.getByText(/已更新变更字段/)).toBeVisible();
  const preview = page.getByLabel("交接预览");
  await expect(preview).toContainText("改为 JSON");
  await expect(preview).toContainText("批次代号为 TM-17");
  await expect(preview).not.toContainText(/CSV|XLSX/);
  await expect(page.getByRole("link", { name: /原文/ })).toHaveCount(2);
});
test("已过期内容保留原文，不可复制，也不显示为证据异常", async ({ page }) => {
  await page.goto("/tests/frontend/task-memory.html?status=applied&expired");
  await expect(page.getByText(/还没有可复用的约定/)).toBeVisible();
  await page.getByRole("button", { name: "工作历史", exact: true }).click();
  await page.getByRole("button", { name: "历史 1" }).click();
  await expect(page.locator("tbody tr").first()).toContainText("已过期");
  await page.getByRole("button", { name: "查看详情", exact: true }).click();
  await expect(page.getByText(/全部内容已过期/)).toBeVisible();
  await expect(page.getByText(/有效至 2025-01-31/)).toBeVisible();
  await expect(
    page.getByRole("button", { name: "复制交接摘要" }),
  ).toBeDisabled();
  await expect(page.getByText(/部分证据已变化/)).toHaveCount(0);
  await expect(page.getByRole("link", { name: /原文/ })).toHaveCount(1);
});

test("对话管理随快捷授权开启，核对操作结果并在高级设置中单独关闭", async ({
  page,
}) => {
  await page.goto("/tests/frontend/task-memory.html?from=claude&receipt");
  const button = (name: string) =>
    page.getByRole("button", { name, exact: true });
  await button("设置自动记忆").click();
  await expect(page.getByText(/忘记会移除本地记忆/)).toBeVisible();
  await button("自动整理并用于对话").click();
  await expect(page.getByText(/最近一次对话操作.*已记住/)).toBeVisible();
  await page.getByText("在对话里管理记忆").click();
  await expect(page.getByText(/临时会话和未授权项目/)).toBeVisible();
  await expect(page.getByText(/忘掉刚才的决定/)).toBeVisible();
  await button("高级设置").click();
  const control = page.getByRole("checkbox", { name: /允许在 Claude Code/ });
  await expect(control).toBeChecked();
  await control.click();
  await button("检查授权范围").click();
  await expect(page.getByRole("alert")).not.toContainText("移除唯一匹配");
  await button("确认授权并整理").click();
  await expect(page.getByText("在对话里管理记忆")).toHaveCount(0);
  await expect(page.getByText(/最近一次对话操作/)).toHaveCount(0);
  await expect(page.getByText(/明确决定自动记住/)).toBeVisible();
});

test("会话和项目记忆均可核对原文并补存，成功后不再提供重复入口", async ({
  page,
}) => {
  for (const view of ["conversation", "from=claude"]) {
    await page.goto("/tests/frontend/task-memory.html?missed&" + view);
    if (view === "conversation")
      await page.getByRole("button", { name: "记忆 · 待补存" }).click();
    await expect(page.getByText("松林返修登记统一采用 CSV 格式")).toBeVisible();
    await expect(page.getByRole("link", { name: "核对原文" })).toHaveAttribute(
      "href",
      "#/sessions/claude?anchor=ev0",
    );
    const retry = page.getByRole("button", { name: "一键补存" });
    await retry.click();
    await expect(
      page.getByText("已补存这条项目约定。", { exact: true }),
    ).toBeVisible();
    if (view === "conversation")
      await expect(
        page.getByRole("button", { name: "记忆 · 已补存" }),
      ).toBeVisible();
    await expect(retry).toHaveCount(0);
  }
});
test("本机自动重试时仍可核对原文并手动补存", async ({ page }) => {
  await page.goto(
    "/tests/frontend/task-memory.html?conversation&missed&retrying",
  );
  await page.getByRole("button", { name: "记忆 · 自动重试中" }).click();
  const pending = page.getByRole("region", { name: "待补存指令" });
  await expect(pending.getByText(/正在本机自动重试/)).toBeVisible();
  await expect(pending.getByRole("link", { name: "核对原文" })).toBeVisible();
  await pending.getByRole("button", { name: "一键补存" }).click();
  await expect(pending).toHaveCount(0);
  await expect(
    page.getByRole("button", { name: "记忆 · 已补存" }),
  ).toBeVisible();
});

test("多轮漏记能逐条补存，较早的指令不会被其他轮次覆盖", async ({ page }) => {
  const view = "/tests/frontend/task-memory.html?multiturn&offline";
  await page.goto(view);
  await expect(
    page.getByRole("navigation", { name: "待补存会话" }).getByRole("link"),
  ).toHaveAttribute("href", "#/task-memory?from=claude");
  for (const mode of ["conversation", "from=claude"]) {
    await page.goto(view + "&" + mode);
    if (mode === "conversation")
      await page.getByRole("button", { name: "记忆 · 待补存 2 条" }).click();
    const group = page.getByRole("region", { name: "待补存指令" });
    await expect(group.getByRole("button", { name: "一键补存" })).toHaveCount(
      2,
    );
    const older = group.getByRole("listitem").filter({ hasText: "月末归档" });
    await expect(older.getByRole("link")).toHaveAttribute(
      "href",
      "#/sessions/claude?anchor=ev1",
    );
    await older.getByRole("button").click();
    await expect(older).toHaveCount(0);
    await expect(group.getByText("海棠结算采用北京时间")).toBeVisible();
    await expect(group.getByRole("link")).toHaveAttribute(
      "href",
      "#/sessions/claude?anchor=ev2",
    );
    await group.getByRole("button").click();
    await expect(group).toHaveCount(0);
    await expect(
      page.getByText("已补存这条项目约定。", { exact: true }),
    ).toBeVisible();
  }
});
test("补存失败不显示成功，临时会话和已过期指令不提供补存", async ({ page }) => {
  const view = "/tests/frontend/task-memory.html?conversation&";
  const retry = page.getByRole("button", { name: "一键补存" });
  await page.goto(view + "missed&retryFailed");
  await page.getByRole("button", { name: "记忆 · 待补存" }).click();
  await retry.click();
  await expect(page.getByText(/未能确认补存结果/)).toBeVisible();
  await expect(page.getByText(/已(记住|补存)这条项目约定/)).toHaveCount(0);
  await page.goto(view + "missed&temporary");
  await page.getByRole("button", { name: "临时会话" }).click();
  await expect(retry).toHaveCount(0);
  await expect(page.getByText(/松林返修/)).toHaveCount(0);
  await page.goto(view + "denied");
  await page.getByRole("button", { name: "记忆 · 未处理" }).click();
  await expect(page.getByText(/已过期，没有记住/)).toBeVisible();
  await expect(retry).toHaveCount(0);
});

test("会话内区分自动决定和附带给模型的原文，直接撤销", async ({ page }) => {
  const button = (name: string) =>
    page.getByRole("button", { name, exact: true });
  await page.goto(
    "/tests/frontend/task-memory.html?conversation&status=applied",
  );
  await button("记忆 · 已自动记住").click();
  await expect(page.getByText(/本会话最近一次操作/)).toBeVisible();
  await expect(page.getByText("改为 JSON")).toBeVisible();
  await expect(page.getByRole("link", { name: "查看原文" })).toHaveAttribute(
    "href",
    "#/sessions/claude?anchor=ev1",
  );
  await button("撤销这条记忆").click();
  await expect(page.getByText(/已停止自动带入/)).toBeVisible();
  await expect(button("撤销这条记忆")).toHaveCount(0);
  await page.keyboard.press("Escape");
  await expect(button("记忆 · 已撤销")).toBeFocused();
  await page.goto(
    "/tests/frontend/task-memory.html?conversation&status=applied&attached",
  );
  await button("记忆 · 已发送").click();
  await page.getByText("为什么引用这条记忆").first().click();
  await expect(page.getByText(/不代表模型已采纳/)).toBeVisible();
  await expect(
    page.getByRole("link", { name: /OpenCode 原文/ }),
  ).toHaveAttribute("href", "#/sessions/opencode?anchor=ev2");
  await expect(
    page.getByRole("link", { name: "管理项目记忆" }),
  ).toHaveAttribute("href", "#/task-memory?from=claude");
  await button("撤销这条记忆").click();
  await expect(page.getByText(/撤销这条记忆，旧分享/)).toBeVisible();
  await expect(page.getByText("改为 JSON")).toHaveCount(0);
});

test("交接回答只提示可疑之处，保留原始依据和反馈入口", async ({ page }) => {
  await page.setViewportSize({ width: 375, height: 675 });
  await page.goto(
    "/tests/frontend/task-memory.html?conversation&status=applied&attached&check=review",
  );
  const trigger = page.getByRole("button", { name: "回答待核对" });
  await expect(trigger).toContainText("原记录仍是未验证");
  await trigger.click();
  const region = page.getByRole("region", { name: "回答核对" });
  await expect(region.getByRole("alert")).toContainText("执行结果");
  await expect(region).toContainText("编号原文 · 验收编号为 DOC-19");
  await expect(region.getByText("查看 Agent 回答")).toHaveAttribute(
    "href",
    /anchor=a%2F2/,
  );
  await expect(page.getByText("回答与项目事实冲突")).toHaveCount(0);
  await expect(page.getByText("仅发送计算结果或规则。")).toHaveCount(0);
  await expect(page.getByText("这次不相关").first()).toBeVisible();
});

test("回答冲突在会话入口直接提示，能定位到对应问题、回答和当前文件", async ({
  page,
}) => {
  await page.setViewportSize({ width: 375, height: 675 });
  await page.goto(
    "/tests/frontend/task-memory.html?conversation&status=applied&attached&check=conflict",
  );
  const trigger = page.getByRole("button", { name: "回答与项目事实冲突" });
  await expect(trigger).toContainText("第 3 步 · 接收方");
  await trigger.click();
  const region = page.getByRole("region", { name: "Worksha 核验结论" });
  await expect(region.getByRole("alert")).toContainText(
    "项目依据 · Counter.value",
  );
  await expect(region.getByRole("alert")).toContainText(
    "Agent 回答 · NotificationBell.count",
  );
  await expect(region).toContainText("接收方共更换 2 次");
  const correction = page.getByRole("button", { name: "这条记忆错了" });
  await expect(correction).toHaveCount(0);
  await page.getByText("反馈与更正").click();
  await expect(correction).toBeVisible();
  await page.getByText("反馈与更正").click();
  await region.getByText("查看核验依据").click();
  await expect(region.getByText("src/sidebar.tsx · L14、L29")).toBeVisible();
  await expect(region.getByText("查看原问题")).toHaveAttribute(
    "href",
    "#/sessions/claude?anchor=q%2F1",
  );
  await expect(region.getByText("查看 Agent 回答")).toHaveAttribute(
    "href",
    "#/sessions/claude?anchor=a%2F2",
  );
  expect(await region.evaluate((el) => el.scrollWidth <= el.clientWidth)).toBe(
    true,
  );
  await region.getByText("查看 Agent 回答").click();
  await expect(page).toHaveURL(/#\/sessions\/claude\?anchor=a%2F2$/);
  await expect(region).toBeHidden();
});

test("未收到回答、部分核对和依据过期不会被显示为整段回答正确", async ({
  page,
}) => {
  for (const [check, message] of Object.entries({
    pending: "尚未读到本轮回答",
    unknown: "无法逐项对应回答",
    partial: "已核对 5 / 7 项",
    matched: "已核对 7 / 7 项",
    stale: "已隐藏原结论",
    legacy: "旧记录未保留推演摘要",
  })) {
    await page.goto(
      "/tests/frontend/task-memory.html?conversation&status=applied&attached&check=" +
        check,
    );
    const unavailable = check === "stale" || check === "legacy";
    const trigger = page.getByRole("button", {
      name: unavailable ? "记忆 · 已发送" : "Worksha 核验结论",
    });
    if (!unavailable) await expect(trigger).toContainText("Counter.value=13");
    await trigger.click();
    await expect(page.getByText(message).first()).toBeVisible();
    await expect(page.getByText("回答与项目事实冲突")).toHaveCount(0);
    if (unavailable || check === "pending")
      await expect(page.getByText("查看 Agent 回答")).toHaveCount(0);
    if (unavailable)
      await expect(page.getByText(/Counter.value/)).toHaveCount(0);
  }
});

test("对话直接显示记忆摘要，解释本次及历史引用，原文一一对应", async ({
  page,
}) => {
  await page.setViewportSize({ width: 375, height: 675 });
  await page.goto(
    "/tests/frontend/task-memory.html?conversation&status=applied&attached&earlier",
  );
  const trigger = page.getByRole("button", { name: "记忆 · 已发送" });
  await expect(trigger).toContainText("账单导出 · 改为 JSON");
  await trigger.click();
  await page.getByText("为什么引用这条记忆").first().click();
  await expect(page.getByText(/问题点名了这项任务/)).toBeVisible();
  await page.getByText("更早的引用 · 1").click();
  await page.getByText("为什么引用这条记忆").last().click();
  await expect(page.getByText(/你在继续这项任务/)).toBeVisible();
  await expect(page.locator("details a")).toHaveAttribute(
    "href",
    "#/sessions/opencode?anchor=ev3",
  );
  await expect(page.getByRole("group", { name: "评价这条记忆" })).toHaveCount(
    1,
  );
  await expect(page.getByRole("dialog")).toBeInViewport({ ratio: 0.95 });
  await page.keyboard.press("Escape");
  await expect(trigger).toBeFocused();
  await page.goto(
    "/tests/frontend/task-memory.html?conversation&status=applied&attached&legacy",
  );
  await trigger.click();
  await page.getByText("为什么引用这条记忆").first().click();
  await expect(page.getByText("未记录引用原因。")).toBeVisible();
});

test("会话内更正只改用户编辑的内容，保留其他条目并确认整项撤销", async ({
  page,
}) => {
  await page.goto(
    "/tests/frontend/task-memory.html?conversation&status=applied&multi",
  );
  const button = (name: string) =>
    page.getByRole("button", { name, exact: true });
  await button("记忆 · 已自动记住").click();
  await button("更正").click();
  const field = page.getByRole("textbox", { name: "更正记忆内容 1" });
  await expect(field).toHaveValue("改为 JSON");
  await expect(button("确认更正")).toBeDisabled();
  await field.fill(" ");
  await expect(button("确认更正")).toBeDisabled();
  await field.fill("账单默认改为 XLSX");
  await button("确认更正").click();
  await expect(page.getByText(/已更正项目记忆/)).toBeVisible();
  await expect(page.getByText("账单默认改为 XLSX")).toBeVisible();
  await expect(page.getByText("按上海时区结算")).toBeVisible();
  await expect(page.getByText(/由你更正/)).toHaveCount(1);
  await expect(page.getByRole("link", { name: "查看原文 1" })).toHaveAttribute(
    "href",
    "#/sessions/claude?anchor=ev1",
  );
  await button("撤销整项").click();
  await expect(page.getByText(/共 2 条/)).toBeVisible();
  await button("取消").click();
  await button("撤销整项").click();
  await button("确认撤销整项").click();
  await expect(page.getByText(/已停止自动带入/)).toBeVisible();
  await expect(button("更正")).toHaveCount(0);
});

test("直接更正已附带的记忆后不篡改旧回执，过期和失效来源不能覆盖", async ({
  page,
}) => {
  const open = async (suffix: string) => {
    await page.goto(
      "/tests/frontend/task-memory.html?conversation&status=applied&attached" +
        suffix,
    );
    await page.getByRole("button", { name: "记忆 · 已发送" }).click();
    await page
      .getByRole("button", { name: "这条记忆错了", exact: true })
      .click();
  };
  await open("&unverified");
  await expect(page.getByRole("alert")).toContainText("来源不可用");
  await expect(page.getByRole("textbox")).toHaveCount(0);
  await open("&staleEdit");
  await page.getByRole("textbox").fill("不应保存的旧值");
  await page.getByRole("button", { name: "确认更正" }).click();
  await expect(page.getByRole("alert")).toContainText("未能确认更正结果");
  await expect(page.getByText(/不应保存/)).toHaveCount(0);
  await open("");
  await page.getByRole("textbox").fill("更正后为 XLSX");
  await page.getByRole("button", { name: "确认更正" }).click();
  await expect(page.getByText(/已更正项目记忆/)).toBeVisible();
  await expect(
    page.getByText(/最近一次附带记忆|改为 JSON|更正后为 XLSX/),
  ).toHaveCount(0);
});

test("在记忆详情查看及清除已保存的评价，不撤销记忆", async ({ page }) => {
  await page.goto("/tests/frontend/task-memory.html?status=applied&rated");
  await page.getByRole("button", { name: "查看详情", exact: true }).click();
  const history = page.getByRole("region", { name: "已保存的反馈" });
  await expect(history).toContainText("项目路由 · 此服务版本已停用");
  await history.getByRole("button", { name: "解除服务停用" }).click();
  await expect(history).toHaveCount(0);
  await expect(page.getByText("已清除反馈，记忆内容未变。")).toBeVisible();
  await expect(page.getByRole("button", { name: "更正与补充" })).toBeVisible();
});

test("只评价当前附带记录，允许修改和取消，过期时不乐观更新", async ({
  page,
}) => {
  const path =
    "/tests/frontend/task-memory.html?conversation&status=applied&attached";
  const button = (name: string) =>
    page.getByRole("button", { name, exact: true });
  await page.goto(path);
  await button("记忆 · 已发送").click();
  await button("有帮助").click();
  await expect(button("有帮助")).toHaveAttribute("aria-pressed", "true");
  await button("这次不相关").click();
  await expect(button("有帮助")).toHaveAttribute("aria-pressed", "true");
  await expect(button("这次不相关")).toHaveAttribute("aria-pressed", "true");
  await expect(page.getByText(/只标记了这次引用/)).toBeVisible();
  await button("这次不相关").click();
  await expect(button("这次不相关")).toHaveAttribute("aria-pressed", "false");
  await page.goto(path + "&feedbackFailed");
  await button("记忆 · 已发送").click();
  await button("有帮助").click();
  await expect(page.getByRole("alert")).toContainText("未能保存反馈");
  await expect(button("有帮助")).toHaveAttribute("aria-pressed", "false");
  await button("这次不相关").click();
  await expect(page.getByRole("alert")).toContainText("未能标记这次引用");
  await expect(button("这次不相关")).toHaveAttribute("aria-pressed", "false");
});

test("以后不要使用先确认，项目停用、恢复与服务停用相互独立", async ({
  page,
}) => {
  await page.goto(
    "/tests/frontend/task-memory.html?conversation&status=applied&attached",
  );
  const button = (name: string) =>
    page.getByRole("button", { name, exact: true });
  await button("记忆 · 已发送").click();
  await button("以后不要使用").click();
  await expect(page.getByText(/本项目的所有 Agent/)).toBeVisible();
  await button("取消").click();
  await expect(button("恢复自动使用")).toHaveCount(0);
  await button("以后不要使用").click();
  await button("只停用当前服务版本").click();
  await expect(page.getByText(/此服务版本已停用这条记忆/)).toBeVisible();
  await button("以后不要使用").click();
  await button("在本项目停用此项").click();
  await expect(button("恢复自动使用")).toBeVisible();
  await expect(page.getByRole("link", { name: "OpenCode 原文" })).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(button("记忆 · 已发送")).toContainText("已停用自动带入");
  await button("记忆 · 已发送").click();
  await button("恢复自动使用").click();
  await button("确认恢复").click();
  await expect(button("以后不要使用")).toBeVisible();
  await expect(button("解除服务停用")).toBeVisible();
  await button("解除服务停用").click();
  await expect(button("有帮助")).toHaveAttribute("aria-pressed", "false");
});

test("停用失败不会冒充成功，可从项目详情独立恢复", async ({ page }) => {
  const button = (name: string) =>
    page.getByRole("button", { name, exact: true });
  await page.goto(
    "/tests/frontend/task-memory.html?conversation&status=applied&attached&staleUse",
  );
  await button("记忆 · 已发送").click();
  await button("以后不要使用").click();
  await button("在本项目停用此项").click();
  await expect(page.getByRole("alert")).toContainText("未能更改使用范围");
  await expect(button("恢复自动使用")).toHaveCount(0);
  await page.goto("/tests/frontend/task-memory.html?status=applied&paused");
  await button("项目知识").click();
  await expect(page.getByText(/已停用自动带入 · 可在详情恢复/)).toBeVisible();
  await button("查看详情").click();
  await button("恢复自动使用").click();
  await button("确认恢复").click();
  await expect(button("以后不要使用")).toBeVisible();
  await expect(page.getByLabel("交接预览")).toContainText("改为 JSON");
});

test("停用后更正保留原设置，单次标记不会解除旧版服务限制", async ({ page }) => {
  const button = (name: string) =>
    page.getByRole("button", { name, exact: true });
  await page.goto(
    "/tests/frontend/task-memory.html?conversation&status=applied&attached&rated&paused",
  );
  await button("记忆 · 已发送").click();
  await button("这次不相关").click();
  await expect(button("解除服务停用")).toBeVisible();
  await expect(button("这次不相关")).toHaveAttribute("aria-pressed", "true");
  await button("这条记忆错了").click();
  await expect(page.getByText(/本项目仍停用自动带入/)).toBeVisible();
  await page.getByRole("textbox").fill("以后改为 CSV");
  await button("确认更正").click();
  await expect(page.getByText(/项目停用设置会保留/)).toBeVisible();
});

test("冲突前后值可见，记录更新后不重试撤销", async ({ page }) => {
  await page.goto(
    "/tests/frontend/task-memory.html?conversation&status=conflict",
  );
  await page.getByRole("button", { name: "记忆 · 有新说法" }).click();
  await expect(page.getByText(/原决定 · 原格式 CSV/)).toBeVisible();
  await expect(page.getByText(/新建议 · 改为 JSON/)).toBeVisible();
  await expect(page.getByText("撤销这条记忆")).toHaveCount(0);
  await page.goto(
    "/tests/frontend/task-memory.html?conversation&status=applied&stale",
  );
  await page.getByRole("button", { name: "记忆 · 已自动记住" }).click();
  await page.getByText("撤销这条记忆").click();
  await expect(page.getByRole("alert")).toContainText("未能确认撤销结果");
  await expect(
    page.getByRole("button", { name: "记忆 · 已更新" }),
  ).toBeVisible();
  await expect(page.getByText("撤销这条记忆")).toHaveCount(0);
});

test("新会话丢弃迟到的旧记录，临时与不可核对状态不显示正文", async ({
  page,
}) => {
  await page.goto(
    "/tests/frontend/task-memory.html?conversation&status=applied&slow",
  );
  await page.getByRole("button", { name: "项目记忆" }).click();
  await expect(page.getByText(/正在核对记忆/)).toBeVisible();
  await page.keyboard.press("Escape");
  await page.getByRole("button", { name: "切换会话" }).click();
  await page.getByRole("button", { name: "临时会话" }).click();
  await expect(page.getByText(/临时会话不参与/)).toBeVisible();
  await page.evaluate(() =>
    window.dispatchEvent(new Event("release-activity")),
  );
  await expect(page.getByRole("button", { name: "临时会话" })).toBeVisible();
  await expect(page.getByText(/改为 JSON|撤销这条记忆/)).toHaveCount(0);
  await page.goto("/tests/frontend/task-memory.html?conversation&failure");
  await page.getByRole("button", { name: "项目记忆" }).click();
  await expect(page.getByRole("alert")).toContainText("暂时无法核对");
  await expect(page.getByText(/本次对话还没使用或保存记忆/)).toHaveCount(0);
});
test("交接按阶段列出未验证项和验收条件，勾选不夹带自述和模型结论", async ({
  page,
}) => {
  await page.goto("/tests/frontend/task-memory.html?progress&review&milestone");
  await page.getByRole("button", { name: "准备交接" }).click();
  const brief = page.getByLabel("将要复制的交接内容");
  await expect(brief).not.toContainText("billing.md");
  await expect(page.getByText(/相邻阶段的待办/)).toBeVisible();
  await page.getByRole("button", { name: /选取未验证项和检查清单/ }).click();
  await expect(brief).toContainText(
    /尚待验证.*跨日验证尚未完成.*下一步与检查清单.*Phase 2.*#L40.*验收条件.*#L42/s,
  );
  await expect(brief).not.toContainText("旧账单样例");
  await expect(brief).not.toContainText("模型推测");
  await page.getByRole("button", { name: /取消选取检查清单/ }).click();
  await expect(brief).not.toContainText("billing.md");
});

test("知识候选按依据排序，核验过期或来源不可用时不显示文件结论", async ({
  page,
}) => {
  const path =
    "/tests/frontend/task-memory.html?restart&history&topics&status=uncertain";
  const row = page.locator("tbody tr").first();
  await page.goto(path + "&priority");
  await expect(row).toContainText("较早的依据");
  await expect(row).toContainText("有文件支持");
  await expect(row).toContainText("当前文档明确了金额单位");
  await expect(row).toContainText("确认前不会自动带入");
  await page.goto(path + "&fact");
  await expect(row).toContainText("部分有文件依据");
  await expect(row).toContainText("尚无跨日测试结果");
  await page.goto(path + "&staleFact");
  await expect(row).toContainText("原结论已隐藏");
  await expect(row).not.toContainText("尚无跨日测试结果");
  await expect(row).not.toContainText("已锁定账单不再切分");
  await page.goto(path + "&fact&unverified");
  await expect(row).toContainText("来源无法核对");
  await expect(row).not.toContainText("尚无跨日测试结果");
});

test("部分核实后只展示可独立使用的规则，缺口留在详情", async ({ page }) => {
  await page.goto(
    "/tests/frontend/task-memory.html?restart&history&topics&status=uncertain&projectState=active&fact&scoped",
  );
  const row = page.locator("tbody tr").first();
  await expect(row).toContainText("账单按结算时区切分");
  await expect(row).toContainText("相关时自动使用");
  await expect(row).not.toContainText("尚无跨日测试结果");
  await row.click();
  await expect(page.getByText(/仅带入这部分/)).toBeVisible();
  await expect(page.getByText(/尚无跨日测试结果/)).toBeVisible();
});

test("项目文件暂时不可读时等待，恢复后自动核验，无需手动刷新", async ({
  page,
}) => {
  await page.goto(
    "/tests/frontend/task-memory.html?restart&history&topics&status=uncertain&projectState=active&pendingFiles",
  );
  const waiting = page.getByText(/等待访问项目文件/);
  await expect(waiting).toBeVisible();
  await expect(page.getByText("相关时自动使用")).toHaveCount(0);
  await expect(waiting).toHaveCount(0);
  await expect(page.locator("tbody tr").first()).toContainText(
    "相关时自动使用",
  );
});

test("项目规则自动使用，只有冲突进入决策列表，原始记录留在历史", async ({
  page,
}) => {
  const path =
    "/tests/frontend/task-memory.html?restart&history&topics&status=uncertain&projectState=";
  const button = (name: string) =>
    page.getByRole("button", { name, exact: true });
  await page.goto(path + "active");
  await expect(page.locator("tbody tr").first()).toContainText(
    "账单按结算时区切分",
  );
  await expect(page.locator("tbody tr").first()).toContainText(
    "相关时自动使用",
  );
  await expect(page.getByText(/需要你决定|确认前不会自动带入/)).toHaveCount(0);
  await button("项目知识").click();
  await expect(button("已核验 1")).toBeVisible();
  await page.goto(path + "decision");
  await button("需要你决定 1").click();
  await expect(button("查看建议")).toBeVisible();
  await button("查看建议").click();
  await expect(button("保留现行规范，撤销建议")).toBeVisible();
  await page.goto(path + "background");
  await expect(page.getByRole("button", { name: /需要你决定/ })).toHaveCount(0);
  await button("工作历史").click();
  await button("历史归纳 1").click();
  await expect(page.locator("tbody tr").first()).toContainText("仅供查阅");
});

test("多任务只展示未结束的工作，切换后按来源刷新进度", async ({ page }) => {
  await page.goto("/tests/frontend/task-memory.html?progress&review&parallel");
  const todo = page.getByLabel("接着做");
  await expect(todo).toContainText("移动端尚未验证");
  await expect(todo).toContainText("用户反馈");
  await todo.getByRole("button", { name: "展开切换任务" }).click();
  await expect(page.getByRole("option", { name: /已结束的迁移/ })).toHaveCount(
    0,
  );
  await expect(page.getByRole("option")).toHaveCount(2);
  await page.getByRole("option").filter({ hasNotText: "账单校验" }).click();
  await expect(todo).toContainText("下一步补跨日测试");
  await expect(todo).not.toContainText("移动端尚未验证");
});
