import { expect, test } from "@playwright/test";

const start = "/tests/frontend/tables.html?mode=workspace#/requests?range=all";
const tabSelector = "[data-workspace-tab]";

test("a session row previews in the reader and its title opens a workspace tab", async ({
  page,
}) => {
  await page.setViewportSize({ width: 1280, height: 860 });
  await page.goto("/tests/frontend/tables.html?mode=activity#/sessions");
  const table = page.getByRole("region", { name: "会话记录" });
  const title = table.getByRole("link", { name: "修复登录", exact: true });
  await expect(title).toBeVisible();
  const row = table.getByRole("row").filter({
    has: page.getByRole("link", { name: "修复登录", exact: true }),
  });
  await row.click({ position: { x: 16, y: 18 } });
  await expect(row).toHaveAttribute("aria-selected", "true");
  await expect(page).toHaveURL(/#\/sessions$/);
  await expect(page.locator(tabSelector)).toHaveCount(0);
  await expect(
    page.getByRole("button", { name: "检视栏", exact: true }),
  ).toHaveAttribute("aria-pressed", "false");
  await title.click();
  await expect(page.locator(tabSelector)).toHaveAttribute(
    "data-workspace-tab",
    "session:claude:a",
  );
});

test("closing the session reader exposes the prototype columns in order", async ({
  page,
}) => {
  await page.setViewportSize({ width: 1280, height: 860 });
  await page.goto("/tests/frontend/tables.html?mode=activity#/sessions");
  await expect(
    page.getByRole("tablist", { name: "会话状态" }).getByRole("tab"),
  ).toHaveText(["全部", "进行中", "已结束"]);
  await page.getByRole("button", { name: "收起阅读器", exact: true }).click();
  await expect(
    page.getByRole("region", { name: "会话记录" }).getByRole("columnheader"),
  ).toHaveText([
    "会话标题",
    "所属项目",
    "Agent · 主用模型",
    "消息与调用记录",
    "Token / 归属",
    "状态",
  ]);
});

test("returning from call history restores the session search and preview", async ({
  page,
}) => {
  await page.setViewportSize({ width: 1280, height: 860 });
  await page.goto("/tests/frontend/tables.html?mode=activity#/sessions");
  const search = page.getByRole("textbox", { name: "搜索会话" });
  await search.fill("整理");
  const row = page
    .getByRole("region", { name: "会话记录" })
    .getByRole("row")
    .filter({ hasText: "整理组件" });
  await row.press("Enter");
  await expect(row).toHaveAttribute("aria-selected", "true");
  const reader = page.getByRole("region", { name: "会话内容" });
  await reader.getByRole("link", { name: "调用记录", exact: true }).click();
  await expect(page).toHaveURL(/#\/requests\?session=claude%3Ab/);
  await page.getByRole("button", { name: "后退", exact: true }).click();
  await expect(page).toHaveURL(/#\/sessions$/);
  await expect(search).toHaveValue("整理");
  await expect(row).toHaveAttribute("aria-selected", "true");
  await expect(reader.getByRole("heading", { name: "整理组件" })).toBeVisible();
});

test("the session call view opens an inspector from a log row", async ({
  page,
}) => {
  await page.setViewportSize({ width: 1280, height: 860 });
  await page.goto("/tests/frontend/tables.html?mode=projects-page#/requests");
  await page.getByRole("link", { name: "请求与调用日志", exact: true }).click();
  await expect(
    page.getByRole("tablist", { name: "调用类型筛选" }).getByRole("tab"),
  ).toHaveText(["全部记录", "模型请求", "MCP 调用", "Skill", "工具执行"]);
  const table = page.getByRole("region", { name: "调用日志表" });
  await expect(table.getByRole("columnheader")).toHaveText([
    "时间",
    "类型",
    "Agent · 项目",
    "调用目标 (模型 · 供应商 / MCP / Skill / 工具)",
    "耗时 / TTFT",
    "状态",
  ]);
  const statusColumn = table.getByRole("columnheader", { name: "状态" });
  await expect(
    page.getByRole("complementary", { name: "调用详情" }),
  ).toHaveCount(0);
  await expect
    .poll(() =>
      statusColumn.evaluate((header) => {
        const tableRegion = header.closest('[data-slot="data-table"]')!;
        return (
          header.getBoundingClientRect().right -
          tableRegion.getBoundingClientRect().right
        );
      }),
    )
    .toBeLessThanOrEqual(1);

  await page.getByRole("tab", { name: "MCP 调用", exact: true }).click();
  const row = table.getByRole("row").nth(1);
  await row.click({ position: { x: 16, y: 14 } });
  await expect(row).toHaveAttribute("aria-selected", "true");
  const detail = page.getByRole("complementary", { name: "调用详情" });
  await expect(
    detail.getByRole("heading", { name: "Fixture MCP.read" }),
  ).toBeVisible();
  await expect(
    detail.getByRole("link", { name: "在会话阅读器中定位轮次" }),
  ).toBeVisible();
  await page.getByRole("combobox", { name: "调用来源" }).click();
  await page.getByRole("option", { name: "原生", exact: true }).click();
  await expect(row).toHaveAttribute("aria-selected", "true");
  await expect(
    detail.getByRole("heading", { name: "Fixture MCP.read" }),
  ).toBeVisible();
  await expect(page).toHaveURL(/#\/requests\?tab=calls$/);
  await page.getByRole("button", { name: "收起详情栏" }).click();
  await expect(detail).toHaveCount(0);
  await expect(row).toHaveAttribute("aria-selected", "true");
  await expect(row).toBeFocused();
  await page.getByRole("button", { name: "展开详情栏" }).click();
  await expect(detail).toBeVisible();
});

test("long invocation fields stay on one line within the flush six-column desktop layout", async ({
  page,
}) => {
  await page.setViewportSize({ width: 1280, height: 860 });
  await page.goto(
    "/tests/frontend/tables.html?mode=workspace&longLog=1#/requests?tab=calls",
  );
  const table = page.getByRole("region", { name: "调用日志表" });
  const row = table.getByRole("row", {
    name: /claude-sonnet-4-6-fixture-long-model/,
  });
  await row.click();
  const detail = page.getByRole("complementary", { name: "调用详情" });
  await expect(
    detail.getByRole("heading", {
      name: "claude-sonnet-4-6-fixture-long-model",
    }),
  ).toBeVisible();
  await expect(detail).toContainText("较长的验收项目名称");
  await expect(table.getByRole("columnheader")).toHaveText([
    "时间",
    "类型",
    "Agent · 项目",
    "调用目标",
    "耗时 / TTFT",
    "状态",
  ]);
  const target = row.getByTitle(
    /claude-sonnet-4-6-fixture-long-model · 较长的验收供应商名称/,
  );
  await expect(target).toBeVisible();
  expect(
    await target.evaluate((element) => ({
      clipped: element.scrollWidth > element.clientWidth,
      whiteSpace: getComputedStyle(element).whiteSpace,
    })),
  ).toEqual({ clipped: true, whiteSpace: "nowrap" });
  const heights = await table
    .locator("tbody tr")
    .evaluateAll((rows) =>
      rows.map((row) => row.getBoundingClientRect().height),
    );
  expect(heights.length).toBeGreaterThan(1);
  expect(Math.max(...heights) - Math.min(...heights)).toBeLessThanOrEqual(1);

  const seam = await page
    .locator("[data-invocation-table-viewport]")
    .evaluate((viewport) => {
      const stage = viewport.closest('[data-slot="page-content"]')!;
      const frame =
        viewport.querySelector("table")!.parentElement!.parentElement!
          .parentElement!;
      const edge = viewport.getBoundingClientRect();
      const frameBounds = frame.getBoundingClientRect();
      const status = viewport
        .querySelector("th:last-child span")!
        .getBoundingClientRect();
      const inspector = stage.querySelector("[data-invocation-inspector]")!;
      const inspectorStyle = getComputedStyle(inspector);
      return {
        frameBleeds:
          frameBounds.left < edge.left &&
          frameBounds.right > edge.right &&
          frameBounds.top < edge.top,
        tableClips: getComputedStyle(viewport).overflowX === "hidden",
        statusVisible:
          status.right -
            parseFloat(
              getComputedStyle(viewport.querySelector("th:last-child span")!)
                .paddingRight,
            ) <=
          edge.right,
        aligned:
          Math.abs(edge.right - inspector.getBoundingClientRect().left) < 1,
        inspectorBorder: inspectorStyle.borderLeftWidth,
        inspectorShadow: inspectorStyle.boxShadow,
      };
    });
  expect(seam).toEqual({
    frameBleeds: true,
    tableClips: true,
    statusVisible: true,
    aligned: true,
    inspectorBorder: "1px",
    inspectorShadow: "none",
  });
});

test("narrow log detail closes to the same selected and focused row", async ({
  page,
}) => {
  await page.setViewportSize({ width: 720, height: 560 });
  await page.goto(
    "/tests/frontend/tables.html?mode=projects-page#/requests?tab=calls",
  );
  await page.getByRole("tab", { name: "MCP 调用", exact: true }).click();
  const row = page
    .getByRole("region", { name: "调用日志表" })
    .getByRole("row", { name: /Fixture MCP\.read/ });
  await row.press("Enter");
  const drawer = page.getByRole("dialog", { name: "调用详情" });
  await expect(
    drawer.getByRole("heading", { name: "Fixture MCP.read" }),
  ).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(drawer).toHaveCount(0);
  await expect(row).toHaveAttribute("aria-selected", "true");
  await expect(row).toBeFocused();
});

test("reuses the preview and preserves Home scroll, bounds, and filters", async ({
  page,
}) => {
  await page.setViewportSize({ width: 1280, height: 860 });
  await page.goto(start);
  const layout = page.locator("[data-workspace-layout]");
  const bound = await layout.boundingBox();
  const preview = page.locator(tabSelector);
  for (const id of ["req-1", "req-2", "req-3"]) {
    await page.locator(`[data-request-id="${id}"]`).click();
    await expect(preview).toHaveCount(1);
    await expect(preview).toHaveAttribute(
      "data-workspace-tab",
      `request:${id}`,
    );
    await expect(
      page.getByRole("complementary", { name: "应用导航" }),
    ).toHaveCount(0);
    expect(await layout.boundingBox()).toEqual(bound);
    await page
      .getByRole("button", { name: /返回|← 请求与调用日志/ })
      .first()
      .click();
    await expect(page).toHaveURL(/range=all/);
  }
  await page.locator('[data-request-id="req-4"]').dblclick();
  await expect(
    page.locator('[data-workspace-tab="request:req-4"]'),
  ).toHaveAttribute("data-pinned", "true");
  await page.keyboard.press("Meta+1");
  const list = page.locator("[data-request-toolbar]").locator("..");
  await list.evaluate((element) => {
    element.scrollTop = 300;
  });
  const scroll = await list.evaluate((element) => element.scrollTop);
  expect(scroll).toBeGreaterThan(0);
  await page.keyboard.press("Meta+k");
  await page.getByPlaceholder("搜索页面、标签或插件入口…").fill("req-4");
  await page.keyboard.press("Enter");
  await expect(page).toHaveURL(/requests\/req-4/);
  await page.keyboard.press("Meta+w");
  await expect(
    page.locator('[data-workspace-tab="request:req-4"]'),
  ).toHaveCount(0);
  await page.keyboard.press("Meta+1");
  expect(await list.evaluate((element) => element.scrollTop)).toBe(scroll);
});

test("long pinned tabs preserve a native drag region and pause hidden detail polling", async ({
  page,
}) => {
  await page.goto(start);
  for (let i = 1; i <= 10; i++) {
    await page
      .locator(`[data-request-id="req-${i}"]`)
      .click({ modifiers: ["Meta"] });
    await expect(page.locator(tabSelector)).toHaveCount(i);
    if (i < 10)
      await page.getByRole("button", { name: "Home", exact: true }).click();
  }
  for (const width of [1280, 960]) {
    await page.setViewportSize({ width, height: 860 });
    expect(
      (await page.getByLabel("窗口拖拽区").boundingBox())!.width,
    ).toBeGreaterThanOrEqual(64);
  }
  await expect
    .poll(() => page.evaluate(() => window.workspaceReads["req-10"] ?? 0))
    .toBeGreaterThan(0);
  const reads = await page.evaluate(() => ({ ...window.workspaceReads }));
  await expect
    .poll(() => page.evaluate(() => window.workspaceReads["req-10"]), {
      timeout: 8_000,
    })
    .toBeGreaterThan(reads["req-10"]);
  expect(await page.evaluate(() => window.workspaceReads["req-1"])).toBe(
    reads["req-1"],
  );
});

test("linked sessions open in a second pinned tab and keep the request", async ({
  page,
}) => {
  await page.goto(start);
  const request = page.locator('[data-workspace-tab="request:req-1"]');
  await page.locator('[data-request-id="req-1"]').click();
  await expect(request).toHaveAttribute("data-pinned", "false");
  await page.getByRole("link", { name: "打开关联会话" }).click();
  const session = page.locator(
    '[data-workspace-tab="session:workspace-linked-session"]',
  );
  await expect(session).toHaveAttribute("data-pinned", "true");
  await expect(page).toHaveURL(/sessions\/workspace-linked-session/);
  await expect(page.locator(tabSelector)).toHaveCount(2);
  await request.click();
  await expect(page).toHaveURL(/requests\/req-1/);
  await session.click();
  await expect(page).toHaveURL(/sessions\/workspace-linked-session/);
});

test("publishes the selected provider model and protects referenced connections", async ({
  page,
}) => {
  await page.goto(
    "/tests/frontend/tables.html?mode=workspace&providerLifecycle#/providers",
  );
  await page.getByRole("button", { name: "添加供应商", exact: true }).click();
  const wizard = page.getByRole("region", { name: "添加模型供应商" });
  await wizard.getByRole("combobox", { name: "供应商", exact: true }).click();
  await page.getByRole("option", { name: "Ollama", exact: true }).click();
  const advanced = wizard.getByRole("button", {
    name: "高级设置",
    exact: true,
  });
  await expect(advanced).toHaveAttribute("aria-expanded", "false");
  await advanced.click();
  await wizard.getByRole("combobox", { name: "接口协议", exact: true }).click();
  await page
    .getByRole("option", { name: "Chat Completions", exact: true })
    .click();
  await wizard
    .getByRole("textbox", { name: "连接名称（可选）" })
    .fill("验收供应商");
  await wizard.getByRole("button", { name: "下一步" }).click();
  await wizard.getByRole("button", { name: "继续并获取模型" }).click();
  await wizard.getByRole("combobox", { name: "默认模型" }).click();
  await page.getByRole("option", { name: /Test Alternate/ }).click();
  await wizard
    .getByRole("checkbox", { name: "同时生成同名默认模型服务" })
    .check();
  await wizard.getByRole("button", { name: "保存并前往绑定 Agent" }).click();
  await expect(page).toHaveURL(/#\/agents\/opencode-cli\?tab=connection/);

  await page.getByRole("button", { name: "Home", exact: true }).click();
  await page.setViewportSize({ width: 720, height: 560 });
  const search = page.getByRole("textbox", { name: "搜索模型或供应商" });
  await search.fill("test-alternate");
  const modelDetail = page.getByRole("link", {
    name: "查看 test-alternate 详情",
  });
  await expect(modelDetail).toBeInViewport();
  await modelDetail.focus();
  await page.keyboard.press("Enter");
  await expect(page).toHaveURL(/#\/providers\/_model%3Atest-alternate/);
  const detail = page.getByRole("region", { name: "模型详情", exact: true });
  await expect(
    detail.getByRole("heading", { name: "test-alternate", exact: true }),
  ).toBeVisible();
  await page.setViewportSize({ width: 1280, height: 860 });
  await detail.getByRole("link", { name: "管理模型", exact: true }).click();
  await expect(page.getByRole("textbox", { name: "搜索模型 ID" })).toHaveValue(
    "test-alternate",
  );
  const model = page.getByRole("row", { name: /test-alternate/ });
  await expect(model).toContainText("默认模型");
  await model.getByRole("switch", { name: "启用模型 test-alternate" }).click();
  await expect(
    page.getByText("停用模型影响下游服务", { exact: true }),
  ).toBeVisible();
  const remove = page.getByRole("button", { name: "删除供应商", exact: true });
  await remove.click();
  const guard = page.getByRole("dialog", { name: "删除供应商" });
  await expect(guard).toContainText("供应商仍被下游引用");
  await expect(guard).toContainText("验收供应商");
  await expect(guard.getByRole("button", { name: "确认删除" })).toBeDisabled();
  await guard.getByRole("button", { name: "取消" }).click();

  await page.getByRole("button", { name: "Home", exact: true }).click();
  await expect(search).toHaveValue("test-alternate");
  await page.getByRole("tab", { name: "连接与账号", exact: true }).click();
  await page.getByRole("link", { name: "独立供应商", exact: true }).click();
  const standalone = page.locator('[data-workspace-tab="provider:fixture-0"]');
  await expect(standalone).toBeVisible();
  await remove.click();
  await guard.getByRole("button", { name: "确认删除" }).click();
  await expect(standalone).toHaveCount(0);
  await expect(page).toHaveURL(/#\/providers$/);
  await expect(
    page.getByRole("link", { name: "独立供应商", exact: true }),
  ).toHaveCount(0);
});

test("model service edits are promoted and every close path protects the draft", async ({
  page,
}) => {
  await page.goto("/tests/frontend/model-services.html");
  await page.getByRole("link", { name: "编程服务", exact: true }).click();
  const tab = page.locator('[data-workspace-tab^="service:"]');
  await expect(tab).toHaveAttribute("data-pinned", "false");
  const name = page.getByRole("textbox", { name: "服务名称", exact: true });
  await name.fill("编程服务待发布");
  await page.getByRole("button", { name: "Flash", exact: true }).click();
  const modelName = page.getByRole("textbox", {
    name: "显示名称",
    exact: true,
  });
  await expect(modelName).toHaveValue("Flash");
  await expect(tab).toHaveAttribute("data-pinned", "true");
  const guard = page.getByRole("dialog", { name: "标签含有未保存修改" });
  await page
    .getByRole("button", { name: "关闭标签 编程服务", exact: true })
    .click();
  await expect(guard).toBeVisible();
  await guard.getByRole("button", { name: "继续编辑" }).click();
  await page.keyboard.press("Meta+w");
  await expect(guard).toBeVisible();
  await guard.getByRole("button", { name: "继续编辑" }).click();
  await expect(name).toHaveValue("编程服务待发布");
  await page.getByRole("button", { name: "Home", exact: true }).click();
  await page.getByRole("button", { name: "新建模型服务", exact: true }).click();
  await page.getByRole("button", { name: "标签操作", exact: true }).click();
  await page.getByRole("menuitem", { name: /关闭其他动态标签/ }).click();
  await expect(guard).toBeVisible();
  await guard.getByRole("button", { name: "继续编辑" }).click();
  await tab.getByRole("button", { name: /有未发布变更 编程服务/ }).click();
  await expect(name).toHaveValue("编程服务待发布");
  await expect(modelName).toHaveValue("Flash");
  await page.getByRole("button", { name: "标签操作", exact: true }).click();
  await page.getByRole("menuitem", { name: /关闭全部动态标签/ }).click();
  await expect(guard).toBeVisible();
  await guard.getByRole("button", { name: "放弃未保存修改" }).click();
  await expect(tab).toHaveCount(0);
  await expect(
    page.getByRole("link", { name: "编程服务", exact: true }),
  ).toBeVisible();
});

test("request filters remain within the first 172 pixels of the viewport", async ({
  page,
}) => {
  await page.setViewportSize({ width: 1280, height: 860 });
  await page.goto(start);
  const toolbar = page.locator("[data-request-toolbar]");
  await expect(
    toolbar.getByRole("slider", { name: "请求时间分布" }),
  ).toBeVisible();
  await expect(
    page.getByRole("link", { name: "MCP 工具目录", exact: true }),
  ).toBeVisible();
  const bounds = (await toolbar.boundingBox())!;
  expect(bounds.y + bounds.height).toBeLessThanOrEqual(172);
});
