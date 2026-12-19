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
  const card = page.getByRole("group", { name: "周期已知 Token" });
  const breakdown = card.getByRole("definition");
  const share = page.getByRole("region", { name: "模型 Token 占比" });
  await expect(share.getByRole("listitem")).toHaveText([
    "large-model9090%",
    "small-model1010%",
  ]);
  await expect(card).toContainText(/100\s*tok/);
  await expect(breakdown).toHaveText(["88", "0 0.0%", "12"]);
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
  await expect(card).toContainText("30 天 已知 Token");
  await expect(card).toContainText(/10\s*tok/);
  await expect(breakdown).toHaveText(["8", "0 0.0%", "2"]);
  await expect(share.getByRole("listitem")).toHaveText(["small-model10100%"]);
  await expect(share.getByRole("link")).toHaveAttribute(
    "href",
    /provider=fixture-a&metric=tokens&dimension=model/,
  );
  await page.getByRole("tab", { name: "费用", exact: true }).click();
  await expect(share.getByRole("listitem")).toHaveText(["small-model10100%"]);
  await page.getByLabel("趋势供应商").click();
  await page.getByRole("option", { name: "供应商 B", exact: true }).click();
  await expect(breakdown).toHaveText(["80", "—", "10"]);
  await expect(share.getByRole("listitem")).toHaveText(["large-model90100%"]);
  await share.getByRole("link").press("Enter");
  await expect(page).toHaveURL(
    /#\/requests\?range=custom&source=unified&provider=fixture-b&metric=tokens&dimension=model&start=.+&end=.+&tab=trends$/,
  );
});

test("token breakdown shares the largest unit and fits compact five-column widths", async ({
  page,
}) => {
  await page.setViewportSize({ width: 1200, height: 860 });
  await page.goto(
    "/tests/frontend/tables.html?mode=activity&largeTokens&dailyCost=mixed#/overview",
  );
  const card = page.getByRole("group", { name: "周期已知 Token" });
  await expect(card).toContainText(/15亿\s*tok/);
  await expect(card.getByRole("term")).toHaveText([
    "输入",
    "其中缓存命中",
    "输出",
  ]);
  await expect(card.getByRole("definition")).toHaveText([
    "14.6亿",
    "0.9877亿 6.8%",
    "0.4亿",
  ]);
  await expect(card).toHaveAttribute("title", /其中缓存命中 98,765,432/);
  await expect(card).toHaveAttribute("title", /缓存命中率 6\.8%/);
  const metrics = page.getByRole("region", { name: "实时核心指标" });
  await expect(metrics).not.toContainText(/首字延迟|实时输出速率|本轮 Token/);
  const share = metrics.getByRole("region", { name: "模型 Token 占比" });
  await expect(share.getByRole("listitem")).toHaveText([
    "deepseek-flash10亿66.7%",
    /provider\/.+3亿20%/,
    "deepseek-v4-pro1.5亿10%",
    "其他 2 个模型0.5亿3.3%",
  ]);
  await expect(
    share.getByRole("img", { name: /^已知 Token 分布/ }),
  ).toHaveAccessibleName(/deepseek-flash · 1,000,000,000 Token · 66.7%/);
  expect(await share.evaluate((el) => el.scrollWidth <= el.clientWidth)).toBe(
    true,
  );
  const cache = card.getByText("其中缓存命中");
  const hitCount = card.getByText("0.9877亿", { exact: true });
  const rate = card.getByText("6.8%");
  const countBox = (await hitCount.boundingBox())!;
  const rateBox = (await rate.boundingBox())!;
  expect(rateBox.x).toBeGreaterThan(countBox.x + countBox.width);
  expect(rateBox.y).toBe(countBox.y);
  const label = (await cache.boundingBox())!;
  expect(label.x + label.width).toBeLessThanOrEqual(
    (await hitCount.boundingBox())!.x,
  );
  expect(await cache.evaluate((el) => el.scrollWidth <= el.clientWidth)).toBe(
    true,
  );
  await page.setViewportSize({ width: 720, height: 860 });
  const heading = share.getByRole("heading");
  expect(
    await heading.evaluate(
      (el) =>
        el.clientHeight <= parseFloat(getComputedStyle(el).lineHeight) + 1,
    ),
  ).toBe(true);
  for (const region of [
    share,
    metrics.getByRole("group", { name: "今日网关费用" }),
  ]) {
    expect(
      await region.evaluate((el) => el.scrollWidth <= el.clientWidth),
    ).toBe(true);
  }
});

test("model distribution distinguishes no activity, missing reports and tiny nonzero shares", async ({
  page,
}) => {
  const share = page.getByRole("region", { name: "模型 Token 占比" });
  for (const [mode, note] of [
    ["empty", "所选范围内暂无调用"],
    ["missing", "调用未上报 Token 用量"],
    ["zero", "已知用量为 0，暂无占比"],
  ]) {
    await page.goto(
      `/tests/frontend/tables.html?mode=activity&shareCase=${mode}#/overview`,
    );
    await expect(share).toContainText(note);
    await expect(
      share.getByRole("img", { name: /^已知 Token 分布/ }),
    ).toHaveCount(0);
  }
  await page.goto(
    "/tests/frontend/tables.html?mode=activity&shareCase=tiny#/overview",
  );
  await expect(share).toContainText(">99.9%");
  await expect(share).toContainText("<0.1%");
});

test("today's gateway amount keeps actual, estimated and unpriced attempts separate across filters", async ({
  page,
}) => {
  await page.goto(
    "/tests/frontend/tables.html?mode=activity&dailyCost=mixed#/overview",
  );
  const cost = page.getByRole("group", { name: "今日网关费用" });
  await expect(cost).toContainText("0.1235 USD");
  await expect(cost).toContainText("实际 0.1 USD");
  await expect(cost).toContainText("估算 0.023456789 USD");
  await expect(cost).toContainText("3 次费用未知");
  await expect(cost).toHaveAttribute(
    "title",
    /3 次 · 调用不在已核实价格的适用期内/,
  );
  await page.getByRole("tab", { name: "官方订阅直连", exact: true }).click();
  await page.getByRole("tab", { name: "30d", exact: true }).click();
  await expect(cost).toContainText("0.1235 USD");
  await cost.getByRole("button").press("Enter");
  await expect(page).toHaveURL(
    /#\/requests\?tab=trends&range=today&source=gateway&metric=cost&dimension=model$/,
  );
});

test("the gateway card never substitutes unknown call count for an amount or reports a rounded zero", async ({
  page,
}) => {
  const cost = page.getByRole("group", { name: "今日网关费用" });
  for (const [mode, note] of [
    ["unknown", "76 次费用未知"],
    ["empty", "今日暂无网关请求"],
    ["subscription", "仅使用订阅额度"],
  ]) {
    await page.goto(
      `/tests/frontend/tables.html?mode=activity&dailyCost=${mode}#/overview`,
    );
    await expect(cost).toContainText(note);
    await expect(cost).toHaveAttribute("data-state", "unavailable");
    await expect(cost).not.toContainText("USD");
  }
  await page.goto(
    "/tests/frontend/tables.html?mode=activity&dailyCost=zero#/overview",
  );
  await expect(cost).toContainText("实际 0 USD");
  await page.goto(
    "/tests/frontend/tables.html?mode=activity&dailyCost=tiny#/overview",
  );
  await expect(cost).toContainText("< 0.0001 USD");
  await expect(cost).toContainText("估算 0.000000004 USD");
});

test("an old gateway day is not shown during the midnight refresh or after a read error", async ({
  page,
}) => {
  await page.clock.install({ time: new Date("2026-12-15T15:59:45Z") });
  await page.goto(
    "/tests/frontend/tables.html?mode=activity&dailyCost=mixed#/overview",
  );
  const cost = page.getByRole("group", { name: "今日网关费用" });
  await expect(cost).toContainText("0.1235 USD");
  await page.evaluate(() => {
    window.holdDailyCost = true;
  });
  await page.clock.fastForward(20000);
  await expect(cost).toContainText("正在更新今日费用");
  await expect(cost).not.toContainText("USD");
  await page.evaluate(() => {
    window.holdDailyCost = false;
  });
  await page.clock.fastForward(2000);
  await expect(cost).toContainText("0.1235 USD");
  await page.evaluate(() => {
    window.activityCase = "error";
  });
  await page.clock.fastForward(2000);
  await expect(cost).toContainText("网关费用读取失败");
  await expect(cost).not.toContainText("USD");
});
