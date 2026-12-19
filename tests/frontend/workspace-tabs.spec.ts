import { expect, test } from "@playwright/test";

const start = "/tests/frontend/tables.html?mode=workspace#/requests?range=all";

test("Worksha logo and title fit alongside the drag region at minimum width", async ({
  page,
}) => {
  await page.setViewportSize({ width: 720, height: 560 });
  await page.goto(start);
  const header = page.getByLabel("窗口工具栏");
  await expect(header.getByText("Worksha", { exact: true })).toBeVisible();
  const logo = header.locator('img[src="/worksha.svg"]');
  await expect(logo).toBeVisible();
  await expect
    .poll(() => logo.evaluate((img: HTMLImageElement) => img.naturalWidth))
    .toBeGreaterThan(0);
  expect(
    (await header.getByLabel("窗口拖拽区").boundingBox())!.width,
  ).toBeGreaterThanOrEqual(64);
});

test("a session row previews in the reader and its title opens the session detail directly", async ({
  page,
}) => {
  await page.setViewportSize({ width: 1280, height: 860 });
  await page.goto("/tests/frontend/tables.html?mode=activity#/sessions");
  await page.getByRole("button", { name: "展开阅读器", exact: true }).click();
  const table = page.getByRole("region", { name: "会话记录" });
  const title = table.getByRole("link", { name: "修复登录", exact: true });
  await expect(title).toBeVisible();
  const row = table.getByRole("row").filter({
    has: page.getByRole("link", { name: "修复登录", exact: true }),
  });
  await row.click({ position: { x: 16, y: 18 } });
  await expect(row).toHaveAttribute("aria-selected", "true");
  await expect(page).toHaveURL(/#\/sessions$/);
  await expect(
    page.getByRole("button", { name: "检视栏", exact: true }),
  ).toHaveAttribute("aria-pressed", "false");
  await title.click();
  await expect(page).toHaveURL(/#\/sessions\/claude%3Aa/);
  await expect(
    page.getByRole("complementary", { name: "应用导航" }),
  ).toBeVisible();
  await expect(
    page.getByRole("navigation", { name: "资源位置" }),
  ).toContainText("修复登录");
});

test("closing the session reader exposes the prototype columns in order", async ({
  page,
}) => {
  await page.setViewportSize({ width: 1280, height: 860 });
  await page.goto("/tests/frontend/tables.html?mode=activity#/sessions");
  await expect(
    page.getByRole("tablist", { name: "会话状态" }).getByRole("tab"),
  ).toHaveText(["全部", "进行中", "已结束"]);
  await expect(
    page.getByRole("region", { name: "会话记录" }).getByRole("columnheader"),
  ).toHaveText([
    "会话标题",
    "所属项目",
    "Agent · 主用模型",
    "消息与调用记录",
    "Token / 缓存 · 归属",
    "状态",
  ]);
});

test("returning from call history restores the session search and preview", async ({
  page,
}) => {
  await page.setViewportSize({ width: 1280, height: 860 });
  await page.goto("/tests/frontend/tables.html?mode=activity#/sessions");
  await page.getByRole("button", { name: "展开阅读器", exact: true }).click();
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
  ).toHaveText(["全部", "模型", "MCP", "Skill", "工具"]);
  const table = page.getByRole("region", { name: "调用日志表" });
  await expect(table.getByRole("columnheader")).toHaveText([
    "时间",
    "类型",
    "Agent · 项目",
    "调用目标 (模型 · 供应商 / MCP / Skill / 工具)",
    "Token / 缓存",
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

  await page.getByRole("tab", { name: "MCP", exact: true }).click();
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
  await expect(page).toHaveURL(/#\/requests\?kind=mcp&source=native$/);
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
  await page.goto("/tests/frontend/tables.html?mode=projects-page#/requests");
  await page.getByRole("tab", { name: "MCP", exact: true }).click();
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

test("single-stack navigation opens details immediately, keeps the sidebar visible, and restores collection filters", async ({
  page,
}) => {
  await page.setViewportSize({ width: 1280, height: 860 });
  await page.goto(start);
  const layout = page.locator("[data-workspace-layout]");
  const bound = await layout.boundingBox();
  for (const id of ["req-1", "req-2", "req-3"]) {
    await page.locator(`[data-request-id="${id}"]`).click();
    await page
      .getByRole("complementary", { name: "调用详情" })
      .getByRole("link", { name: "展开完整详情" })
      .click();
    await expect(page).toHaveURL(new RegExp(`requests/${id}`));
    await expect(
      page.getByRole("complementary", { name: "应用导航" }),
    ).toBeVisible();
    await expect(
      page.getByRole("navigation", { name: "资源位置" }),
    ).toContainText(id);
    expect(await layout.boundingBox()).toEqual(bound);
    await page
      .getByRole("button", { name: /← 请求与调用日志/ })
      .first()
      .click();
    await expect(page).toHaveURL(/range=all/);
  }
  await page.keyboard.press("Meta+k");
  await page.getByPlaceholder("搜索页面或插件入口…").fill("模型与供应商");
  await page.keyboard.press("Enter");
  await expect(page).toHaveURL(/#\/providers\?tab=models/);
  await page.getByRole("button", { name: "后退", exact: true }).click();
  await expect(page).toHaveURL(/#\/requests\?range=all/);
});

test("single-stack detail views preserve a native drag region and unmount prior details cleanly", async ({
  page,
}) => {
  await page.goto(start);
  await page.locator('[data-request-id="req-1"]').click();
  await page
    .getByRole("complementary", { name: "调用详情" })
    .getByRole("link", { name: "展开完整详情" })
    .click();
  await expect(page).toHaveURL(/requests\/req-1/);
  await expect
    .poll(() => page.evaluate(() => window.workspaceReads["req-1"] ?? 0))
    .toBeGreaterThan(0);
  const firstReads = await page.evaluate(() => window.workspaceReads["req-1"]);

  await page.getByRole("button", { name: /← 请求与调用日志/ }).click();
  await page.locator('[data-request-id="req-2"]').click();
  await page
    .getByRole("complementary", { name: "调用详情" })
    .getByRole("link", { name: "展开完整详情" })
    .click();
  await expect(page).toHaveURL(/requests\/req-2/);

  for (const width of [1280, 960]) {
    await page.setViewportSize({ width, height: 860 });
    expect(
      (await page.getByLabel("窗口拖拽区").boundingBox())!.width,
    ).toBeGreaterThanOrEqual(64);
  }
  await expect
    .poll(() => page.evaluate(() => window.workspaceReads["req-2"] ?? 0))
    .toBeGreaterThan(0);
  expect(await page.evaluate(() => window.workspaceReads["req-1"])).toBe(
    firstReads,
  );
});

test("linked sessions navigate directly and Back returns to the originating request", async ({
  page,
}) => {
  await page.goto(start);
  await page.locator('[data-request-id="req-1"]').click();
  await page
    .getByRole("complementary", { name: "调用详情" })
    .getByRole("link", { name: "展开完整详情" })
    .click();
  await expect(page).toHaveURL(/requests\/req-1/);
  await page.getByRole("link", { name: "打开关联会话" }).click();
  await expect(page).toHaveURL(/sessions\/workspace-linked-session/);
  await page.getByRole("button", { name: "后退", exact: true }).click();
  await expect(page).toHaveURL(/requests\/req-1/);
  await page.getByRole("button", { name: "前进", exact: true }).click();
  await expect(page).toHaveURL(/sessions\/workspace-linked-session/);
});

test("the standalone LAN gateway opens when model-services is disabled", async ({
  page,
}) => {
  await page.goto(
    "/tests/frontend/tables.html?mode=workspace&disabledBuiltin=builtin.model-services#/settings?tab=connection",
  );
  await page.getByRole("link", { name: "路由与网关 · 常驻与局域网" }).click();
  await expect(
    page.getByRole("region", { name: "常驻网关与密钥", exact: true }),
  ).toBeVisible();
  await page
    .getByRole("navigation", { name: "供给与连接", exact: true })
    .getByRole("link", { name: "常驻与局域网", exact: true })
    .click();
  await expect(page).toHaveURL(/#\/lan-gateway$/);
  await expect(
    page.getByRole("region", { name: "常驻网关与密钥", exact: true }),
  ).toBeVisible();
});

test("the default call log uses single-layer view links and sidebar omits disabled MCP", async ({
  page,
}) => {
  await page.goto(
    "/tests/frontend/tables.html?mode=workspace&disabledBuiltin=builtin.mcp#/requests",
  );
  const views = page.getByRole("navigation", {
    name: "请求与调用视图",
    exact: true,
  });
  await expect(views.getByRole("link")).toHaveText([
    "调用日志",
    "趋势与热力图",
  ]);
  await expect(
    page
      .getByRole("navigation", { name: "供给与连接", exact: true })
      .getByRole("link", { name: "MCP 工具目录", exact: true }),
  ).toHaveCount(0);
  await views.getByRole("link", { name: "趋势与热力图", exact: true }).click();
  await expect(page).toHaveURL(/tab=trends/);
  await views.getByRole("link", { name: "调用日志", exact: true }).click();
  await expect(page).toHaveURL(/#\/requests$/);
});

test("supplier connection filters survive navigation and the add form guards its draft", async ({
  page,
}) => {
  await page.goto(
    "/tests/frontend/tables.html?mode=workspace&providerLifecycle#/providers?tab=connections",
  );
  const source = page.getByRole("combobox", {
    name: "连接来源筛选",
    exact: true,
  });
  await source.click();
  await page
    .getByRole("option", { name: "API 与本机推理", exact: true })
    .click();
  await expect(page).toHaveURL(/connectionKind=api/);
  const settings = page.getByRole("link", { name: "系统设置", exact: true });
  await settings.click();
  await page.getByRole("button", { name: "后退", exact: true }).click();
  await expect(source).toHaveText("API 与本机推理");

  await page.getByRole("button", { name: "添加供应商", exact: true }).click();
  const wizard = page.getByRole("region", { name: "添加模型供应商" });
  await wizard.getByRole("combobox", { name: "供应商", exact: true }).click();
  await page.getByRole("option", { name: "Ollama", exact: true }).click();
  const name = wizard.getByRole("textbox", { name: "连接名称（可选）" });
  await name.fill("需要保护的草稿");
  await settings.click();
  const confirmation = page.getByRole("dialog", {
    name: "当前页面含有未保存修改",
  });
  await confirmation.getByRole("button", { name: "继续编辑" }).click();
  await expect(name).toHaveValue("需要保护的草稿");
  await settings.click();
  await confirmation.getByRole("button", { name: "放弃未保存修改" }).click();
  await page.getByRole("button", { name: "后退", exact: true }).click();
  await expect(wizard).toHaveCount(0);
  await expect(source).toHaveText("API 与本机推理");
});

test("saves a provider directly without auto-creating a hidden model service and protects referenced connections", async ({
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
  await wizard.getByRole("button", { name: "获取模型", exact: true }).click();
  await wizard.getByRole("combobox", { name: "默认模型" }).click();
  await page.getByRole("option", { name: /Test Alternate/ }).click();
  await expect(
    wizard.getByRole("checkbox", { name: "同时生成同名默认模型服务" }),
  ).toHaveCount(0);
  await wizard.getByRole("button", { name: "保存供应商" }).click();
  await expect(page).toHaveURL(/#\/providers\/custom-.*tab=models/);
  await expect(
    page.getByRole("button", { name: "分配给 Agent", exact: true }),
  ).toBeVisible();

  await page
    .getByRole("button", { name: "← 模型与供应商", exact: true })
    .click();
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

  await page
    .getByRole("button", { name: "← 模型与供应商", exact: true })
    .click();
  await page.getByRole("tab", { name: "供应商连接", exact: true }).click();
  await page.getByRole("link", { name: "独立供应商", exact: true }).click();
  const remove = page.getByRole("button", { name: "删除供应商", exact: true });
  await remove.click();
  const guard = page.getByRole("dialog", { name: "删除供应商" });
  await guard.getByRole("button", { name: "确认删除" }).click();
  await expect(page).toHaveURL(/#\/providers/);
  await expect(
    page.getByRole("link", { name: "独立供应商", exact: true }),
  ).toHaveCount(0);
});

test("model service edits are protected by the route unsaved-changes guard across every exit path", async ({
  page,
}) => {
  await page.goto("/tests/frontend/model-services.html");
  await page.getByRole("link", { name: "编程服务", exact: true }).click();
  const name = page.getByRole("textbox", { name: "服务名称", exact: true });
  await name.fill("编程服务待发布");
  await page.getByRole("button", { name: "配置 Flash", exact: true }).click();
  const memberDialog = page
    .getByRole("dialog")
    .filter({ hasText: "调整显示名称" });
  const modelName = memberDialog.getByRole("textbox", {
    name: "显示名称",
    exact: true,
  });
  await expect(modelName).toHaveValue("Flash");
  await modelName.fill("Flash 极速");
  await memberDialog.getByRole("button", { name: "完成", exact: true }).click();
  await expect(memberDialog).toHaveCount(0);
  const guard = page.getByRole("dialog", { name: "当前页面含有未保存修改" });

  await page.getByRole("button", { name: "← 路由与网关", exact: true }).click();
  await expect(guard).toBeVisible();
  await guard.getByRole("button", { name: "继续编辑" }).click();
  await expect(name).toHaveValue("编程服务待发布");

  await page.getByRole("link", { name: /^插件中心/ }).click();
  await expect(guard).toBeVisible();
  await guard.getByRole("button", { name: "继续编辑" }).click();
  await expect(
    page.getByRole("button", { name: "配置 Flash 极速", exact: true }),
  ).toBeVisible();

  await page.getByRole("button", { name: "← 路由与网关", exact: true }).click();
  await expect(guard).toBeVisible();
  await guard.getByRole("button", { name: "放弃未保存修改" }).click();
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
  await expect(toolbar).toBeVisible();
  await expect(
    page
      .getByRole("navigation", { name: "供给与连接", exact: true })
      .getByRole("link", { name: "MCP 工具目录", exact: true }),
  ).toBeVisible();
  const bounds = (await toolbar.boundingBox())!;
  expect(bounds.y + bounds.height).toBeLessThanOrEqual(172);
  await page.getByRole("link", { name: "趋势与热力图", exact: true }).click();
  await expect(
    toolbar.getByRole("slider", { name: "请求时间分布" }),
  ).toBeVisible();
  const trendsBounds = (await toolbar.boundingBox())!;
  expect(trendsBounds.y + trendsBounds.height).toBeLessThanOrEqual(172);
});
