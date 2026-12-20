import { expect, test } from "@playwright/test";
import type {} from "./activity-fixture";

test("period counts separate distinct sessions from model and MCP executions", async ({
  page,
}) => {
  await page.setViewportSize({ width: 1170, height: 860 });
  await page.goto(
    "/tests/frontend/tables.html?mode=activity&callCounts#/overview",
  );
  const card = page.getByRole("group", { name: "周期观测调用" });
  const details = card.getByRole("definition");
  await expect(card).toContainText(/4,000\s*次/);
  await expect(card.getByRole("term")).toHaveText([
    "会话数",
    "模型调用",
    "MCP 调用",
  ]);
  await expect(details).toHaveText(["32", "3,874", "126"]);
  await expect(card).not.toContainText(/实时在途|已观测会话活动/);
  const trend = card.getByRole("img", { name: "周期模型调用趋势" });
  await expect(trend).toBeVisible();
  expect(
    await card.locator("dl").evaluate((el) => el.scrollWidth <= el.clientWidth),
  ).toBe(true);
  const columns = await card
    .locator("dl > div")
    .evaluateAll((nodes) =>
      nodes.map((node) => node.getBoundingClientRect().toJSON()),
    );
  expect(columns).toHaveLength(3);
  const chartTop = await trend.evaluate(
    (node) => node.getBoundingClientRect().top,
  );
  for (const [i, column] of columns.entries()) {
    expect(column.top).toBe(columns[0].top);
    expect(column.bottom).toBeLessThanOrEqual(chartTop);
    if (i > 0) expect(column.left).toBeGreaterThan(columns[i - 1].right);
  }
  await page.getByRole("tab", { name: "费用", exact: true }).click();
  await expect(details).toHaveText(["32", "3,874", "126"]);
  await expect(trend).toHaveCount(0);
  await page.getByRole("tab", { name: "30d", exact: true }).click();
  await expect(details).toHaveText(["1010万", "1230万", "1110万"]);
  await expect(card).toHaveAttribute("title", /模型调用 12,345,678/);
  expect(
    await card.locator("dl").evaluate((el) => el.scrollWidth <= el.clientWidth),
  ).toBe(true);
  await page.getByRole("tab", { name: "6h", exact: true }).click();
  await expect(card).toContainText(/3\s*次/);
  await expect(details).toHaveText(["1", "0", "3"]);
  await page.getByRole("tab", { name: "模型服务分发", exact: true }).click();
  await expect(card).toContainText(/7\s*次/);
  await expect(details).toHaveText(["—", "7", "—"]);
  await expect(card).toHaveAttribute("title", /合计仅含模型调用/);
  await card.getByRole("button", { name: "查看会话与任务列表" }).press("Enter");
  await expect(page).toHaveURL(/#\/sessions$/);
});

test("overview puts trends and live model activity alongside the four-column task table", async ({
  page,
}) => {
  await page.setViewportSize({ width: 1280, height: 860 });
  await page.goto(
    "/tests/frontend/tables.html?mode=activity&activity=recent-history-attention#/overview",
  );
  const metrics = page.getByRole("region", {
    name: "实时核心指标",
    exact: true,
  });
  const trend = page.getByRole("region", {
    name: "24h 模型调用趋势",
    exact: true,
  });
  const table = page.getByRole("region", { name: "当前活动列表", exact: true });
  await expect(metrics).toBeVisible();
  await expect(trend).toBeVisible();
  await expect(table).toBeVisible();
  await expect(table.getByRole("columnheader")).toHaveText([
    "当前会话任务",
    "首字延迟 (TTFT)",
    "Tokens (每秒)",
    "本轮已花费 Tokens",
  ]);
  expect((await metrics.boundingBox())!.y).toBeLessThan(
    (await trend.boundingBox())!.y,
  );
  expect((await trend.boundingBox())!.y).toBeLessThan(
    (await table.boundingBox())!.y,
  );
  await page
    .getByRole("button", { name: "分发拓扑、流向速率与可用模型快览" })
    .click();
  const live = page.getByRole("region", { name: "实时模型流向", exact: true });
  await expect(live).toBeVisible();
  await expect(live.getByLabel("最近 30 秒 Token 速率")).toBeVisible();
  const ttft = table.getByRole("row").nth(1).getByRole("cell").nth(1);
  await expect(ttft.getByRole("progressbar")).toHaveCount(0);
  await expect(page.getByRole("tab", { name: /^进行中/ })).toHaveAttribute(
    "aria-selected",
    "true",
  );
  const attention = page.getByRole("complementary", { name: "需要关注" });
  const failure = attention.getByRole("link");
  await expect(failure).toHaveAttribute("href", "#/requests/recent-failed");
  await expect(attention).toContainText("HTTP 429");
  await failure.press("Enter");
  await expect(page).toHaveURL(/#\/requests\/recent-failed$/);
  await expect(
    page.getByRole("navigation", { name: "资源位置" }),
  ).toContainText("recent-failed");
  await page.getByRole("button", { name: "← 请求与调用日志" }).click();
  await expect(page).toHaveURL(/#\/requests$/);
  await expect(
    page.getByRole("tablist", { name: "调用类型筛选" }),
  ).toBeVisible();
});

test("idle overview shows recent activity without treating unconfirmed work as completed", async ({
  page,
}) => {
  await page.setViewportSize({ width: 1280, height: 860 });
  await page.goto(
    "/tests/frontend/tables.html?mode=activity&activity=recent-history-expired#/overview",
  );
  await page
    .getByRole("button", { name: "分发拓扑、流向速率与可用模型快览" })
    .click();
  const idle = page.getByRole("status", { name: "实时任务汇总" });
  await expect(idle).toContainText("当前无在途");
  await expect(
    page.getByRole("region", { name: "实时模型流向", exact: true }),
  ).toHaveCount(0);
  await expect(page.getByRole("region", { name: "实时分发拓扑" })).toHaveCount(
    0,
  );
  await expect(page.getByRole("tab", { name: /^近期活动/ })).toHaveAttribute(
    "aria-selected",
    "true",
  );
  const metrics = page.getByRole("region", { name: "实时核心指标" });
  await expect(metrics).toContainText("进行中 · 已观测 0 个");
  await expect(page.getByRole("tab", { name: /^最近完成/ })).toHaveCount(0);
});

test("the overview link scope filters both activity rows and topology", async ({
  page,
}) => {
  await page.goto("/tests/frontend/tables.html?mode=activity#/overview");
  const table = page.getByRole("region", { name: "当前活动列表", exact: true });
  await page
    .getByRole("button", { name: "分发拓扑、流向速率与可用模型快览" })
    .click();
  const topology = page.getByRole("region", { name: "实时分发拓扑" });
  await page.getByRole("tab", { name: "模型服务分发", exact: true }).click();
  await expect(table.getByText(/ · 网关请求/).first()).toBeVisible();
  await expect(table.getByText(/ · 原生记录/)).toHaveCount(0);
  await expect(
    topology.getByText("命中上游与官方订阅", { exact: true }),
  ).toBeVisible();
  await page.getByRole("tab", { name: "官方订阅直连", exact: true }).click();
  await expect(table.getByText("暂无已确认的官方订阅直连活动")).toBeVisible();
  await expect(table.getByText(/ · 网关请求/)).toHaveCount(0);
  await expect(topology).toHaveCount(0);
});

test("topology keeps ongoing and recent routes, then hides when the last route expires", async ({
  page,
}) => {
  const now = new Date("2026-10-24T04:00:00Z");
  await page.clock.install({ time: now });
  await page.goto(
    "/tests/frontend/tables.html?mode=activity&activity=recent-history-topology#/overview",
  );
  await page
    .getByRole("button", { name: "分发拓扑、流向速率与可用模型快览" })
    .click();
  const topology = page.getByRole("region", { name: "实时分发拓扑" });
  await expect(
    topology.getByRole("button", { name: /Claude Code CLI.*进行中/ }),
  ).toBeVisible();
  await expect(topology.getByRole("link", { name: /近期上游/ })).toBeVisible();
  await expect(topology.getByRole("link", { name: /过期上游/ })).toHaveCount(0);

  await page.evaluate(() => {
    window.activityCase = "error";
  });
  await expect(topology.getByText("进行中", { exact: true })).toHaveCount(0);
  await expect(topology.getByRole("link", { name: /近期上游/ })).toBeVisible();

  await page.clock.setSystemTime(new Date(now.getTime() + 60000));
  await page.evaluate(() =>
    document.dispatchEvent(new Event("visibilitychange")),
  );
  await expect(topology).toHaveCount(0);
});

test("idle topology shows the configured default and backup health and opens the binding's rules and budget", async ({
  page,
}) => {
  await page.setViewportSize({ width: 1280, height: 860 });
  await page.goto(
    "/tests/frontend/tables.html?mode=activity&activity=empty&configuredTopology#/overview",
  );
  await page
    .getByRole("button", { name: "分发拓扑、流向速率与可用模型快览" })
    .click();
  const topology = page.getByRole("region", { name: "实时分发拓扑" });
  const agent = topology.getByRole("button", {
    name: /Claude Code CLI.*已配置/,
  });
  await expect(agent).toBeVisible();
  await expect(topology.getByText("进行中", { exact: true })).toHaveCount(0);
  await expect(
    topology.getByRole("link", { name: /默认上游.*无冷却记录/ }),
  ).toBeVisible();
  await topology.getByText("1 个备选", { exact: true }).press("Enter");
  await expect(topology.getByText("备用上游", { exact: true })).toBeVisible();
  await expect(topology.getByText(/冷却中/)).toBeVisible();
  await agent.press("Enter");
  const drawer = page.getByRole("complementary", {
    name: "Agent 原位分发检视栏",
  });
  await expect(
    drawer.getByText("日常模型服务 · 版本 2 · 1 条规则"),
  ).toBeVisible();
  await expect(drawer.getByText("工具请求 · 备用模型")).toBeVisible();
  await expect(
    drawer.getByRole("link", { name: "编辑服务策略" }),
  ).toHaveAttribute(
    "href",
    "#/model-services/00000000-0000-4000-8000-0000000000a1",
  );
  const budget = drawer.getByRole("region", { name: "绑定预算", exact: true });
  await expect(
    budget.getByRole("progressbar", {
      name: /已结算 1,200 Token.*预留 50 Token.*冻结 25 Token/,
    }),
  ).toBeVisible();
  await page.setViewportSize({ width: 720, height: 560 });
  await budget.getByRole("button", { name: "编辑预算" }).click();
  await expect(budget.getByRole("region", { name: "预算设置" })).toBeVisible();
  expect(
    await page.evaluate(() => document.documentElement.scrollWidth),
  ).toBeLessThanOrEqual(720);
  await drawer.getByRole("button", { name: "关闭原位分发面板" }).click();
  await expect(drawer).toHaveCount(0);
  await page.getByRole("tab", { name: "官方订阅直连", exact: true }).click();
  await expect(topology).toHaveCount(0);
});

test("an unconfirmed binding never produces a configured route", async ({
  page,
}) => {
  await page.goto(
    "/tests/frontend/tables.html?mode=activity&activity=empty&configuredTopology=unknown#/overview",
  );
  await page
    .getByRole("button", { name: "分发拓扑、流向速率与可用模型快览" })
    .click();
  await expect(
    page.getByRole("status", { name: "实时任务汇总" }),
  ).toContainText("当前无在途");
  await expect(page.getByRole("region", { name: "实时分发拓扑" })).toHaveCount(
    0,
  );
});
