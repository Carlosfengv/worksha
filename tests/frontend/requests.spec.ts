import { test, expect, type Page } from "@playwright/test";
import type {} from "./requests-harness";

async function openSources(page: Page) {
  await expect(
    page.getByRole("region", { name: "来源与跨源统计", exact: true }),
  ).toBeVisible();
}

async function openRouting(page: Page) {
  await page.getByRole("tab", { name: "路由与尝试", exact: true }).click();
}

test("request detail shows candidate decisions when no upstream send occurred", async ({
  page,
}) => {
  await page.setViewportSize({ width: 720, height: 560 });
  await page.goto(
    "/tests/frontend/requests.html?route-decisions=1#/requests/request-001",
  );
  await openRouting(page);
  const decisions = page.getByRole("region", { name: "候选路由决策" });
  await expect(decisions).toContainText(
    "本轮未向候选发送请求 · 网关返回 HTTP 403",
  );
  await expect(decisions.getByRole("listitem")).toHaveCount(2);
  await expect(decisions.getByRole("listitem").first()).toContainText(
    "主服务 / 子服务入口",
  );
  await expect(decisions.getByRole("listitem").first()).toContainText(
    "子服务 / 模型 A",
  );
  await expect(decisions).toContainText("条目 child-mo");
  await expect(decisions).toContainText(
    "账号池第 2 位 · 上游拒绝此账号访问模型，冷却中",
  );
  await expect(decisions).toContainText("跨模型回退未开启");
  await expect(page.getByRole("region", { name: "重试瀑布图" })).toHaveCount(0);
  await expect(page.getByRole("button", { name: /^尝试 \d/ })).toHaveCount(0);
});

test("local transport skips show the reason without an inference attempt", async ({
  page,
}) => {
  await page.goto(
    "/tests/frontend/requests.html?route-decisions=offline#/requests/request-001",
  );
  await openRouting(page);
  const decisions = page.getByRole("region", { name: "候选路由决策" });
  await expect(decisions).toContainText(
    "本轮未向候选发送请求 · 网关返回 HTTP 503",
  );
  await expect(decisions).toContainText("拒绝连接，未发送推理请求");
  await expect(decisions).toContainText("连接超时，未发送推理请求");
  await expect(page.getByRole("region", { name: "重试瀑布图" })).toHaveCount(0);
});

test("request detail distinguishes an unconfirmed send from a skipped candidate", async ({
  page,
}) => {
  await page.goto(
    "/tests/frontend/requests.html?route-decisions=unknown#/requests/request-001",
  );
  await openRouting(page);
  const decisions = page.getByRole("region", { name: "候选路由决策" });
  await expect(decisions).toContainText("本轮发送 1 次 · 网关返回 HTTP 504");
  await expect(decisions.getByRole("listitem").first()).toContainText(
    "已尝试发送，上游结果未确认",
  );
  await expect(decisions.getByRole("listitem").last()).toContainText(
    "已有请求结果待确认，未尝试",
  );
});

test("request overview, full count, frozen pages, detail and return retain scope", async ({
  page,
}) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  await page.goto(
    "/tests/frontend/requests.html#/requests?range=all&source=gateway",
  );
  const table = page.getByRole("region", { name: "调用日志表", exact: true });
  await expect(table.getByRole("row")).toHaveCount(41);
  await expect(page.getByText("共 85 条记录", { exact: false })).toBeVisible();
  const summary = page.getByRole("group", { name: "模型调用 Token 汇总" });
  await expect(summary).toContainText("仅汇总模型调用");
  await expect(summary).toContainText("总 Token 120");
  await expect(page.getByRole("region", { name: "请求指标概览" })).toHaveCount(
    0,
  );
  await page.getByRole("button", { name: "下一页" }).click();
  await expect(page.getByRole("button", { name: "上一页" })).toBeEnabled();
  await expect(summary).toContainText("总 Token 120");
  await expect(page.getByText("共 85 条记录", { exact: false })).toBeVisible();
  await table.getByRole("row").nth(1).click();
  const inspector = page.getByRole("complementary", { name: "调用详情" });
  await inspector.getByRole("link", { name: "展开完整详情" }).click();
  await expect(page.getByRole("region", { name: "请求详情" })).toContainText(
    "request-040",
  );
  await openRouting(page);
  await page.getByRole("button", { name: /^尝试 1 · 测试 Provider/ }).click();
  await expect(page.getByText("上游报告模型", { exact: true })).toBeVisible();
  await expect(
    page.getByText("fixture-immutable-route-version", { exact: true }),
  ).toBeVisible();
  await expect(page.getByText("轮次准入依据", { exact: true })).toBeVisible();
  await page.getByRole("link", { name: "返回请求列表" }).press("Enter");
  await expect(page).toHaveURL(/source=gateway/);
  await expect(page.getByText("共 85 条记录", { exact: false })).toBeVisible();
});

test("request page defaults to both sources and shows their selected representatives", async ({
  page,
}) => {
  await page.goto("/tests/frontend/requests.html#/requests?range=all");
  await expect(
    page.getByRole("combobox", { name: "调用来源", exact: true }),
  ).toHaveText("全部来源");
  await expect(page.getByText(/129 条记录/)).toBeVisible();
  await expect
    .poll(() => page.evaluate(() => window.requestQueries[0]?.source))
    .toBe("unified");
  await page.getByRole("link", { name: "趋势与热力图", exact: true }).click();
  await openSources(page);
  await expect(page.getByRole("tab", { name: "全部来源" })).toHaveAttribute(
    "aria-selected",
    "true",
  );
  await expect(page.getByText("当前筛选 129 条")).toBeVisible();
  await expect(page.getByText("已折叠 1 条原生响应")).toBeVisible();
});

test("managed OpenCode usage is covered once without claiming a response ID match", async ({
  page,
}) => {
  await page.goto(
    "/tests/frontend/requests.html?managedOpenCode=1#/requests?range=all",
  );
  const summary = page.getByRole("group", { name: "模型调用 Token 汇总" });
  await expect(summary).toContainText("按受管路由折叠 1 条 OpenCode 用量");
  await expect(summary).not.toContainText("重叠");
  await page.getByRole("link", { name: "趋势与热力图", exact: true }).click();
  await openSources(page);
  await expect(
    page.getByText("其中 1 条 OpenCode 用量按受管路由折叠，仅用于统计"),
  ).toBeVisible();
  await expect(page.getByText(/可能与网关请求重叠/)).toHaveCount(0);
  await page.getByRole("tab", { name: "跨来源精确匹配" }).click();
  await expect(page.getByLabel("来源摘要")).toContainText("精确匹配 0");
  await expect(page.getByLabel("来源摘要")).not.toContainText("按受管路由折叠");
});

test("gateway retry waterfall uses measured spans and links only the exact attempt", async ({
  page,
}) => {
  await page.setViewportSize({ width: 720, height: 560 });
  await page.goto(
    "/tests/frontend/requests.html?trace=1#/requests/request-001?range=all",
  );
  await openRouting(page);
  const trace = page.getByRole("region", { name: "重试瀑布图", exact: true });
  await expect(trace.getByRole("heading")).toBeInViewport();
  await expect(trace.getByRole("img")).toHaveCount(2);
  await expect(
    trace.getByRole("img", { name: "从 0 秒 到 0.2 秒" }),
  ).toBeVisible();
  await expect(
    trace.getByRole("img", { name: "从 1.2 秒 到 2 秒" }),
  ).toBeVisible();
  const attempts = trace.getByRole("listitem");
  await expect(attempts.nth(1)).toContainText("耗时 未知");
  await expect(attempts.nth(1)).toContainText("与上次间隔 0.35 秒");
  await expect(attempts.nth(3)).toContainText("相对起点未知");
  await expect(attempts.nth(3)).toContainText("耗时 0.2 秒");
  const jump = trace.getByRole("button", { name: "定位会话调用" });
  await expect(jump).toHaveCount(1);
  await expect(
    attempts.nth(2).getByRole("button", { name: "定位会话调用" }),
  ).toBeVisible();
  await jump.click();
  await expect(page).toHaveURL(/#\/sessions\/session-native\?/);
  const url = new URL(page.url());
  expect(url.hash.split("?")[0]).toBe("#/sessions/session-native");
  const params = new URLSearchParams(url.hash.split("?")[1]);
  expect(params.get("anchor")).toBe("native-0");
  expect(params.get("view")).toBe("timeline");
  expect(params.get("returnTo")).toBe("/requests/request-001?range=all");
});

test("invocation inspector opens the exact retry headers and controls scoped payload capture", async ({
  page,
}) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  await page.goto(
    "/tests/frontend/requests.html?trace=1#/requests?tab=calls&source=gateway",
  );
  await page.getByRole("textbox", { name: "搜索调用日志" }).fill("request-001");
  const table = page.getByRole("region", { name: "调用日志表" });
  await expect(table.getByRole("row")).toHaveCount(2);
  await table.getByRole("row").last().click();
  const detail = page.getByRole("complementary", { name: "调用详情" });
  await detail.getByRole("tab", { name: "请求与响应" }).click();
  await expect(detail.getByRole("region", { name: "请求头" })).toContainText(
    "[已脱敏]",
  );
  await detail.getByRole("tab", { name: "响应头", exact: true }).click();
  await expect(detail.getByRole("region", { name: "响应头" })).toContainText(
    "HTTP 200",
  );
  await detail.getByRole("tab", { name: "响应 JSON", exact: true }).click();
  const responseJson = detail
    .getByRole("region", { name: "响应正文" })
    .locator("pre");
  await expect(responseJson).toContainText("response.output_text.delta");
  expect(JSON.parse((await responseJson.textContent()) ?? "null")).toEqual([
    { type: "response.created", response: { id: "response-0" } },
    { type: "response.output_text.delta", delta: "已保存的模型输出" },
  ]);
  await openRouting(page);
  await detail.getByRole("button", { name: "查看 HTTP 详情" }).first().click();
  const response = detail.getByRole("region", { name: "响应头" });
  await expect(response).toContainText("HTTP 429");
  await expect(response).toContainText("retry-after");
  await expect(response).toContainText("fixture-first");
  await detail
    .getByRole("textbox", { name: "搜索请求头与响应头" })
    .fill("retry");
  await expect(response).toContainText("retry-after");
  await expect(response).not.toContainText("fixture-first");
  await detail.getByRole("tab", { name: "请求 JSON", exact: true }).click();
  const requestJson = detail
    .getByRole("region", { name: "请求正文" })
    .locator("pre");
  await expect(requestJson).toContainText("已保存的模型输入");
  await expect(requestJson).toContainText('"tool_call_id": 9007199254740993');
  expect(JSON.parse((await requestJson.textContent()) ?? "null")).toMatchObject(
    {
      messages: [{ role: "user", content: "已保存的模型输入" }],
      api_key: "[已脱敏]",
    },
  );
  await detail.getByRole("tab", { name: "模型上下文" }).click();
  await expect(
    detail.getByRole("region", { name: "本次尝试发送" }),
  ).toContainText("已保存的模型输入");
  await expect(detail.getByText("采集中", { exact: true })).toBeVisible();
  await detail.getByRole("button", { name: "停止此连接采集" }).click();
  await expect(detail.getByText("已关闭", { exact: true })).toBeVisible();
  await detail.getByRole("button", { name: "开启此连接采集" }).click();
  await expect(detail.getByText("采集中", { exact: true })).toBeVisible();
  await expect(
    detail.getByRole("link", { name: "管理正文留存" }),
  ).toHaveAttribute("href", "#/settings?tab=storage");
  await detail.getByRole("link", { name: "展开完整详情" }).click();
  await expect(page.getByRole("tab", { name: "模型上下文" })).toHaveAttribute(
    "aria-selected",
    "true",
  );
  await expect(
    page.getByRole("region", { name: "本次尝试发送" }),
  ).toContainText("已保存的模型输入");
});

test("client diagnostics survive missing upstream evidence and unknown message roles", async ({
  page,
}) => {
  await page.goto(
    "/tests/frontend/requests.html?trace=1&missing-attempt-evidence=1#/requests/request-001",
  );
  const detail = page.getByRole("region", { name: "请求详情", exact: true });
  await detail.getByRole("tab", { name: "请求与响应" }).click();
  const headers = detail.getByRole("region", { name: "请求头" }).last();
  await expect(headers).toContainText("authorization");
  await detail.getByRole("tab", { name: "网关 ↔ Provider" }).click();
  await expect(headers).toContainText(/未记录向上游发送|未保存此方向的请求头/);
  await detail.getByRole("tab", { name: "客户端 ↔ 网关" }).click();
  await detail.getByRole("tab", { name: "模型上下文" }).click();
  const input = detail.getByRole("region", { name: "客户端提交" });
  await expect(input).toContainText("角色未知的模型输入");
});

test("keyboard detail navigation opens and returns cleanly in a short window", async ({
  page,
}) => {
  await page.setViewportSize({ width: 720, height: 560 });
  await page.goto("/tests/frontend/requests.html#/requests?range=all");
  const table = page.getByRole("region", { name: "调用日志表", exact: true });
  await expect(table.getByRole("row")).toHaveCount(41);
  const trigger = table.getByRole("row").nth(1);
  await trigger.focus();
  await expect(trigger).toBeInViewport();
  await trigger.press("Enter");
  const drawer = page.getByRole("dialog", { name: "调用详情" });
  await drawer.getByRole("link", { name: "展开完整详情" }).click();

  const title = page.getByRole("heading", { name: "请求详情", exact: true });
  await expect(title).toBeFocused();
  await expect(title).toBeInViewport();
  await page.keyboard.press("Tab");
  const back = page.getByRole("link", { name: "返回请求列表", exact: true });
  await expect(back).toBeFocused();
  await expect(back).toBeInViewport();
  await page.keyboard.press("Enter");

  await expect(page).toHaveURL(/range=all/);
  await expect(table).toBeVisible();
});

test("filters, model dimension, slow response and time drilldown preserve explicit scope", async ({
  page,
}) => {
  await page.goto(
    "/tests/frontend/requests.html#/requests?range=all&session=known-session",
  );
  const sessionChip = page.getByRole("button", {
    name: /移除筛选 · 会话 · /,
  });
  await expect(sessionChip).toBeVisible();
  await page.getByRole("combobox", { name: "调用状态", exact: true }).click();
  await page.getByRole("option", { name: "失败", exact: true }).click();
  await expect(page).toHaveURL(/result=failed/);
  await sessionChip.click();
  await expect(page).not.toHaveURL(/session=/);
  await expect(page).toHaveURL(/result=failed/);
  const search = page.getByRole("textbox", { name: "搜索调用日志" });
  await search.fill("slow");
  await search.press("Enter");
  await expect(page).toHaveURL(/search=slow/);
  await expect
    .poll(() => page.evaluate(() => window.requestQueries.at(-1)?.search))
    .toBe("slow");
  await search.fill("request-000");
  await search.press("Enter");
  await expect(page).toHaveURL(/result=failed/);
  await expect(page).toHaveURL(/search=request-000/);
  await expect(page.getByText(/1 条记录/)).toBeVisible();
  await page.waitForTimeout(400);
  await expect(page.getByText(/1 条记录/)).toBeVisible();
  await page.getByRole("link", { name: "趋势与热力图", exact: true }).click();
  await page.getByLabel("拆分维度", { exact: true }).click();
  await page.getByRole("option", { name: "按模型", exact: true }).click();
  await expect(page).toHaveURL(/dimension=model/);
  const calendar = page.getByRole("group", {
    name: /Heatmap\. Use arrow keys/,
  });
  await calendar.focus();
  await page.keyboard.press("End");
  await page.keyboard.press("Enter");
  await expect(page).toHaveURL(/range=custom/);
  await expect(page).toHaveURL(/start=/);
  await expect(page).not.toHaveURL(/tab=trends/);
  await expect(
    page.getByRole("button", { name: /移除筛选 · 时段 · / }),
  ).toBeVisible();
});

test("native export result is shown only for saved files and cancellation stays neutral", async ({
  page,
}) => {
  await page.goto(
    "/tests/frontend/requests.html?export=cancel#/requests?range=all",
  );
  await page.getByRole("button", { name: "导出 CSV" }).click();
  await expect(
    page.getByRole("status").filter({ hasText: "已取消导出" }),
  ).toHaveText("已取消导出");
  await page.goto(
    "/tests/frontend/requests.html?export=fail#/requests?range=all",
  );
  await page.getByRole("button", { name: "导出 CSV" }).click();
  await expect(page.getByRole("alert")).toHaveText("磁盘空间不足");
  await page.goto("/tests/frontend/requests.html#/requests?range=all");
  await page.getByRole("button", { name: "导出 CSV" }).click();
  await expect(
    page.getByRole("status").filter({ hasText: "已导出" }),
  ).toHaveText("已导出 129 条观测记录至 requests.csv");
});

test("export pauses polling during destination selection and resumes after completion", async ({
  page,
}) => {
  await page.clock.install();
  await page.goto(
    "/tests/frontend/requests.html?export=wait#/requests?range=all",
  );
  await page.getByRole("link", { name: "趋势与热力图", exact: true }).click();
  const before = await page.evaluate(() => window.requestQueries.length);
  await page.clock.fastForward(5000);
  await expect
    .poll(() => page.evaluate(() => window.requestQueries.length))
    .toBeGreaterThan(before);
  await page.clock.runFor(20);
  await page.getByRole("button", { name: "导出 CSV", exact: true }).click();
  await expect
    .poll(() => page.evaluate(() => window.requestExports.length))
    .toBe(1);
  const during = await page.evaluate(() => window.requestQueries.length);
  await page.clock.fastForward(60000);
  expect(await page.evaluate(() => window.requestQueries.length)).toBe(during);
  await page.evaluate(() => window.resolveRequestExport?.());
  await expect(
    page.getByRole("status").filter({ hasText: "已导出" }),
  ).toContainText("129 条观测记录");
  await page.clock.fastForward(5000);
  await expect
    .poll(() => page.evaluate(() => window.requestQueries.length))
    .toBeGreaterThan(during);
});

test("narrow screen avoids document overflow on the unified invocation log", async ({
  page,
}) => {
  await page.setViewportSize({ width: 720, height: 820 });
  await page.goto("/tests/frontend/requests.html#/requests?range=all");
  await expect(
    page.getByRole("region", { name: "调用日志表", exact: true }),
  ).toBeVisible();
  expect(
    await page.evaluate(
      () => document.documentElement.scrollWidth <= innerWidth,
    ),
  ).toBe(true);
});

test("native source keeps usable filters, labels response units and opens original evidence", async ({
  page,
}) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  await page.goto(
    "/tests/frontend/requests.html#/requests?range=all&agent=codex-cli&provider=fixture",
  );
  await page.getByRole("combobox", { name: "调用来源", exact: true }).click();
  await page.getByRole("option", { name: "原生", exact: true }).click();
  await expect(page).toHaveURL(/source=native/);
  await expect(page).toHaveURL(/agent=codex-cli/);
  await expect(page).toHaveURL(/provider=fixture/);
  await expect
    .poll(() => page.evaluate(() => window.requestQueries.at(-1)))
    .toMatchObject({ source: "native", provider: "fixture" });
  await expect(page.getByText(/45 条记录/)).toBeVisible();
  await page.getByRole("link", { name: "趋势与热力图", exact: true }).click();
  await expect(
    page.getByRole("region", { name: "请求指标概览" }),
  ).toContainText("逐条响应，不代表已确认 HTTP 请求");
  await page.getByRole("link", { name: "调用日志", exact: true }).click();
  const table = page.getByRole("region", { name: "调用日志表", exact: true });
  await expect(table.getByRole("row")).toHaveCount(41);
  await table.getByRole("row").nth(1).click();
  await page
    .getByRole("complementary", { name: "调用详情" })
    .getByRole("link", { name: "展开完整详情" })
    .click();
  await openRouting(page);
  await expect(page.getByRole("region", { name: "原生证据" })).toContainText(
    "明确响应 ID 一对一关联",
  );
  await expect(page.getByRole("region", { name: "重试瀑布图" })).toHaveCount(0);
  await expect(page.getByRole("region", { name: "原生证据" })).toContainText(
    "用量字段冲突",
  );
  await page.getByRole("button", { name: "查看关联的网关请求" }).click();
  await openRouting(page);
  await expect(
    page.getByRole("region", { name: "跨源关联证据" }),
  ).toContainText("消费只采用网关记录");
  await page.getByRole("link", { name: "返回请求列表" }).press("Enter");
  await expect(page).toHaveURL(/source=native/);
});

test("linked view and export keep explicit source without presenting an additive total", async ({
  page,
}) => {
  await page.goto(
    "/tests/frontend/requests.html#/requests?range=all&tab=trends",
  );
  await openSources(page);
  const sourcePanel = await page
    .getByRole("region", { name: "跨来源统计与采集状态", exact: true })
    .boundingBox();
  const sourceSection = await page
    .getByRole("region", { name: "来源与跨源统计", exact: true })
    .boundingBox();
  expect(sourcePanel!.width).toBeGreaterThan(sourceSection!.width * 0.9);
  await page.getByRole("tab", { name: "跨来源精确匹配", exact: true }).click();
  await expect(page.getByText("当前筛选 1 条", { exact: false })).toBeVisible();
  await expect(
    page.getByRole("region", { name: "来源与跨源统计" }),
  ).toContainText("请求能够打开所属会话时，仍可能缺少用于跨来源匹配的响应 ID");
  await page.getByRole("tab", { name: "原生响应", exact: true }).click();
  await page.getByRole("button", { name: "导出 CSV" }).click();
  await expect(
    page.getByRole("status").filter({ hasText: "已导出" }),
  ).toHaveText("已导出 45 条模型响应记录至 requests.csv");
});

test("no exact match keeps both underlying request sources accessible", async ({
  page,
}) => {
  await page.goto(
    "/tests/frontend/requests.html?noExactMatch=1#/requests?range=all&source=linked",
  );
  await expect(
    page.getByText("当前范围没有按响应 ID 精确匹配的记录", { exact: false }),
  ).toBeVisible();
  await page.getByRole("button", { name: "查看网关请求" }).click();
  await expect(page).toHaveURL(/source=gateway/);
  await page.getByRole("combobox", { name: "调用来源", exact: true }).click();
  await page.getByRole("option", { name: "已关联", exact: true }).click();
  await page.getByRole("button", { name: "查看原生响应" }).click();
  await expect(page).toHaveURL(/source=native/);
});

test("heatmap is collapsed by default, supports keyboard day drilldown and preserves source", async ({
  page,
}) => {
  await page.goto(
    "/tests/frontend/requests.html#/requests?range=all&source=native",
  );
  await expect(
    page.getByLabel("热力图指标", { exact: true }),
  ).not.toBeVisible();
  await page.getByRole("link", { name: "趋势与热力图", exact: true }).click();
  await page.getByLabel("热力图指标", { exact: true }).click();
  await page
    .getByRole("option", { name: "模型响应记录量", exact: true })
    .click();
  const calendar = page.getByRole("group", {
    name: /Heatmap\. Use arrow keys/,
  });
  await calendar.focus();
  await page.keyboard.press("End");
  await page.keyboard.press("Enter");
  await expect(page).toHaveURL(/range=custom/);
  await expect(page).toHaveURL(/source=native/);
  await expect(page).toHaveURL(/start=2026-10-19T00/);
  await expect(page).not.toHaveURL(/tab=trends/);
  await expect(page.getByText(/24 条记录/)).toBeVisible();
});

test("source authorization state and heatmap fit narrow layouts", async ({
  page,
}) => {
  await page.setViewportSize({ width: 720, height: 820 });
  await page.goto(
    "/tests/frontend/requests.html?noConsent=1#/requests?range=all&source=native&tab=trends",
  );
  await openSources(page);
  await expect(
    page.getByText(
      "原生来源尚未授权。可在 Agents 的连接与观测中选择允许读取的来源。",
    ),
  ).toBeVisible();
  expect(
    await page.evaluate(
      () => document.documentElement.scrollWidth <= innerWidth,
    ),
  ).toBe(true);
  await expect(
    page.getByRole("region", { name: "用量热力图", exact: true }),
  ).toContainText("灰色表示未知、未记录或范围外");
});
