import { expect, test } from "@playwright/test";

test("overview separates actual zero, sub-micro estimates and unknown fees while retaining filters", async ({
  page,
}) => {
  await page.goto("/tests/frontend/tables.html?mode=activity#/overview");
  const analysis = page.getByRole("region", {
    name: /模型调用趋势$/,
    exact: true,
  });
  await page.getByLabel("调用统计来源").click();
  await page.getByRole("option", { name: "原生响应记录", exact: true }).click();
  await page.getByRole("tab", { name: "费用", exact: true }).click();
  await expect(analysis.getByLabel("费用构成")).toContainText(
    "实际 — · 估算 — · 2 次费用未知",
  );
  await expect(analysis).toContainText("缺少可核实的价格或用量。");
  await page.getByLabel("调用统计来源").click();
  await page.getByRole("option", { name: "网关请求", exact: true }).click();
  await expect(analysis.getByLabel("费用构成")).toContainText(
    "实际 $0 · 估算 $0.000000004 · 1 次费用未知",
  );
  await expect(analysis).toContainText("费用未知 / 部分");
  await expect(
    analysis.getByRole("region", { name: "模型占比 · 费用" }),
  ).toBeVisible();
  await page
    .getByRole("tablist", { name: "统计周期切换" })
    .getByRole("tab", { name: "6h", exact: true })
    .click();
  await page.getByLabel("首页筛选 Agent").click();
  await page.getByRole("option", { name: "OpenCode CLI", exact: true }).click();
  await expect
    .poll(() => page.evaluate(() => window.overviewReads.at(-1)))
    .toMatchObject({
      agent: "opencode-cli",
      range: 6,
      metric: "cost",
      source: "gateway",
    });
  await expect(analysis.getByLabel("费用构成")).toContainText("$0.000000004");
  await page.getByRole("tab", { name: "Token 用量", exact: true }).click();
  await expect(analysis.getByLabel("费用构成")).toHaveCount(0);
});

test("overview applies a 30-day Provider scope to known Tokens and trends", async ({
  page,
}) => {
  await page.goto(
    "/tests/frontend/tables.html?mode=activity&providerTrend#/overview",
  );
  await page.getByRole("tab", { name: "30d", exact: true }).click();
  await page.getByLabel("趋势供应商").click();
  await page.getByRole("option", { name: "供应商 A", exact: true }).click();
  await page.getByLabel("趋势分组").click();
  await page.getByRole("option", { name: "按 Provider", exact: true }).click();
  await expect
    .poll(() => page.evaluate(() => window.overviewReads.at(-1)))
    .toMatchObject({
      range: 720,
      provider: "fixture-a",
      dimension: "provider",
    });
  const card = page.getByRole("group", { name: "周期已知 Token" });
  await expect(card).toContainText("30 天 已知 Token");
  await expect(card).toContainText(/10\s*tok/);
});
