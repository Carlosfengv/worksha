import { expect, test } from "@playwright/test";
import type {} from "./activity-fixture";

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
  const live = page.getByRole("region", { name: "实时模型流向", exact: true });
  const trend = page.getByRole("region", {
    name: "24h 模型调用趋势",
    exact: true,
  });
  const table = page.getByRole("region", { name: "当前活动列表", exact: true });
  await expect(metrics).toBeVisible();
  await expect(live).toBeVisible();
  await expect(trend).toBeVisible();
  await expect(live.getByLabel("最近 30 秒 Token 速率")).toBeVisible();
  await expect(table.getByRole("columnheader")).toHaveText([
    "当前会话任务",
    "首字延迟 (TTFT)",
    "Tokens (每秒)",
    "本轮已花费 Tokens",
  ]);
  expect((await metrics.boundingBox())!.y).toBeLessThan(
    (await table.boundingBox())!.y,
  );
  expect((await table.boundingBox())!.y).toBeLessThan(
    (await trend.boundingBox())!.y,
  );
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
  await expect(
    page.locator('[data-workspace-tab="request:recent-failed"]'),
  ).toHaveAttribute("data-pinned", "false");
  await page.getByRole("button", { name: "← 请求与调用日志" }).click();
  await expect(page).toHaveURL(/#\/requests\?tab=calls$/);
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
