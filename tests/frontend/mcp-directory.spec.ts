import { expect, test } from "@playwright/test";
import type {} from "./fixtures/tables/context";

const path = "/tests/frontend/tables.html?mode=mcp-page&directory";

test("MCP 区分缺失的会话库和工具归属，未确认调用不进入服务与分析", async ({
  page,
}) => {
  await page.goto(path + "&unverified#/mcp");
  await expect(page.getByText("3 个服务", { exact: true })).toBeVisible();
  await expect(page.getByText(/个有调用，共 53 次/)).toBeVisible();
  await expect(page.getByText(/部分会话未读到/)).toHaveCount(0);
  await expect(page.getByText("来源未知", { exact: true })).toHaveCount(0);
  await page.getByText(/数据来源与读取范围/).click();
  await expect(page.getByText(/未发现本机会话库/)).toBeVisible();
  await expect(page.getByText(/会话读取异常/)).toHaveCount(0);
  await page.getByRole("tab", { name: "调用分析" }).click();
  const analysis = page.getByRole("region", { name: "MCP 调用比较" });
  await expect(analysis.getByText("53", { exact: true }).first()).toBeVisible();
  await expect(analysis).not.toContainText("来源未知");
  await page.getByRole("tab", { name: "服务目录" }).click();
  await page.getByRole("button", { name: /19 次工具调用未计入/ }).click();
  await expect(
    page.getByRole("heading", { name: "未确认服务的工具调用" }),
  ).toBeVisible();
  await expect(page.getByText(/原项目目录已不存在/)).toBeVisible();
  await expect(page.getByRole("tab", { name: /配置来源/ })).toHaveCount(0);
  await expect(
    page.getByRole("button", { name: /调用详情 · sample_project_read/ }),
  ).toBeVisible();
  await page.getByRole("button", { name: "返回 MCP 列表" }).click();
  await page.getByRole("textbox", { name: "搜索 MCP" }).fill("sample_project");
  await expect(page.getByText("没有匹配的 MCP")).toHaveCount(0);
  await page
    .getByRole("button", { name: /sample_project_read.*查看原因/ })
    .click();
  await expect
    .poll(() =>
      page.evaluate(
        () =>
          window.scopeQueries.filter((q) => q.feature === "mcp").at(-1)?.query
            .tool,
      ),
    )
    .toBe("8".repeat(64));
});

test("MCP 启动时不把先读到的 5 次当成总量，自动补齐历史调用", async ({
  page,
}) => {
  await page.clock.install();
  await page.setViewportSize({ width: 1280, height: 860 });
  await page.goto(path + "&startup&stale#/mcp");
  const table = page.getByRole("region", { name: "MCP 聚合列表" });
  await expect(page.getByText("正在统计历史调用")).toBeInViewport();
  await expect(page.getByText(/已检查 1 \/ 3 个会话来源/)).toBeVisible();
  await expect(table.getByText("配置已禁用")).toBeInViewport();
  await expect(table.getByText("issues", { exact: true })).toBeVisible();
  await expect(
    page.getByText(/个有调用，共|个调用数未知|次报错|未见调用/),
  ).toHaveCount(0);
  await expect(table.getByText("5", { exact: true })).toHaveCount(0);
  await page.getByRole("tab", { name: "调用分析" }).click();
  await expect(page.getByText("正在统计历史调用")).toBeVisible();
  await expect(page.getByText("已记录调用")).toHaveCount(0);
  await page.getByRole("tab", { name: "服务目录" }).click();
  await page.evaluate(() => window.releaseMcpRefresh?.());
  await page.clock.fastForward(2200);
  await expect(page.getByText("2 个有调用，共 18,537 次")).toBeVisible();
  await expect(page.getByText("正在统计历史调用")).toHaveCount(0);
  await expect(page.getByText(/部分会话未读到/)).toBeVisible();
  await expect(page.getByText(/MCP 数据读取未完成/)).toHaveCount(0);
  const apps = table.getByRole("row").filter({ hasText: "codex_apps" });
  const agent = apps.getByRole("cell").nth(1);
  await expect(agent).toHaveText("Codex");
  await expect(agent.locator("p")).toHaveAttribute(
    "title",
    /Codex 桌面端.*客户端来源未知/,
  );
  await expect(apps).toContainText("未读到本机配置");
  const tool = apps.getByRole("link", {
    name: /github\.fetch_workflow_run_jobs/,
  });
  await expect(tool).toBeInViewport({ ratio: 1 });
  expect(
    await tool.evaluate((el) => el.scrollWidth <= el.clientWidth + 1),
  ).toBe(true);
  const reads = () =>
    page.evaluate(
      () => window.scopeQueries.filter((q) => q.feature === "mcp").length,
    );
  const settled = await reads();
  await page.clock.fastForward(5500);
  expect(await reads()).toBe(settled);
});

test("MCP 首轮读取按所选 Agent 判断，筛选无结果和详情不提前发布统计", async ({
  page,
}) => {
  await page.goto(path + "&startup#/mcp");
  const search = page.getByRole("textbox", { name: "搜索 MCP" });
  await search.fill("还没有读到的服务");
  await expect(page.getByText("正在统计历史调用")).toBeVisible();
  await expect(page.getByText("没有匹配的 MCP")).toHaveCount(0);
  await search.clear();
  await page.getByRole("link", { name: "issues", exact: true }).click();
  await expect(
    page.getByRole("region", { name: "MCP 聚合详情" }),
  ).toBeVisible();
  await expect(page.getByText("正在统计历史调用")).toBeVisible();
  await expect(page.getByRole("tab", { name: /调用记录/ })).toHaveCount(0);
  await page.getByRole("combobox", { name: "MCP Agent", exact: true }).click();
  await page
    .getByRole("option", { name: "Claude Code CLI", exact: true })
    .click();
  await expect(page.getByRole("tab", { name: /调用记录.*5/ })).toBeVisible();
  await expect(page.getByText("正在统计历史调用")).toHaveCount(0);
});

test("MCP 有历史快照的后台扫描保留统计，未读到配置的服务可筛选", async ({
  page,
}) => {
  await page.goto(path + "&background#/mcp");
  await expect(page.getByText("2 个有调用，共 18,537 次")).toBeVisible();
  await expect(page.getByText("正在更新会话")).toBeVisible();
  await page.getByRole("combobox", { name: "筛选服务" }).click();
  await page.getByRole("option", { name: "未读到本机配置" }).click();
  await expect(
    page.getByRole("link", { name: "files", exact: true }),
  ).toHaveCount(0);
  await page.getByRole("link", { name: "issues", exact: true }).click();
  await page.getByRole("tab", { name: /配置来源/ }).click();
  await expect(page.getByText(/没有检测服务是否在线/)).toBeVisible();
});

test("MCP 统计期间可读配置，完成后各宽度都能直接看到最近调用", async ({
  page,
}) => {
  await page.clock.install();
  await page.setViewportSize({ width: 720, height: 560 });
  await page.goto(path + "&startup#/mcp");
  await page.getByRole("link", { name: "files", exact: true }).click();
  await expect(page.getByText("正在统计历史调用")).toBeVisible();
  await expect(
    page.getByText("/sample/.claude.json", { exact: true }),
  ).toBeVisible();
  await expect(page.getByText("当前范围没有调用记录")).toHaveCount(0);
  await page.getByRole("button", { name: "返回 MCP 列表" }).click();
  await expect(page.getByText("正在统计历史调用")).toBeVisible();
  await page.evaluate(() => window.releaseMcpRefresh?.());
  await page.clock.fastForward(2200);
  const table = page.getByRole("region", { name: "MCP 聚合列表" });
  await expect(page.getByText("2 个有调用，共 18,537 次")).toBeVisible();
  for (const width of [720, 1024, 1100, 1280]) {
    await page.setViewportSize({ width, height: 860 });
    await expect(table.getByText("最近调用", { exact: true })).toBeInViewport({
      ratio: 1,
    });
    await expect
      .poll(
        () =>
          table
            .locator("table")
            .evaluate(
              (el) =>
                el.scrollWidth - el.closest('[role="region"]')!.clientWidth,
            ),
        { message: `MCP 表格溢出 ${width}` },
      )
      .toBeLessThanOrEqual(1);
  }
});

test("MCP 后台刷新后仍能从调用详情回到工具，保持目录键盘位置", async ({
  page,
}) => {
  await page.clock.install();
  await page.goto(path + "#/mcp");
  const service = page.getByRole("link", { name: "issues", exact: true });
  await service.focus();
  await page.clock.fastForward(5200);
  await expect(service).toBeFocused();
  await service.press("Enter");
  const tool = page.getByRole("button", { name: "调用详情 · get_issue" });
  await tool.click();
  await expect(
    page.getByRole("dialog", { name: "MCP 调用详情" }),
  ).toBeVisible();
  await page.clock.fastForward(5200);
  await page.keyboard.press("Escape");
  await expect(tool).toBeFocused();
  await page.clock.fastForward(5200);
  await expect(tool).toBeFocused();
});

test("MCP 插件撤权与完整读取后确认没有调用的提示不同", async ({ page }) => {
  const plugin = "#/mcp?agent=example%3Adesktop";
  await page.goto(path + "&revoked" + plugin);
  await expect(page.getByText(/读取授权已撤销/)).toBeVisible();
  await expect(page.getByText(/无法确认实际数量/)).toBeVisible();
  await expect(page.getByText(/所选插件没有报告/)).toHaveCount(0);
  await page.goto(path + "&complete" + plugin);
  await expect(page.getByText("所选插件没有报告工具调用")).toBeVisible();
});

test("MCP 首屏优先展示最近调用，不加载插件的空表或无关汇总", async ({
  page,
}) => {
  await page.setViewportSize({ width: 720, height: 560 });
  await page.goto(path + "#/mcp");
  const table = page.getByRole("region", { name: "MCP 聚合列表" });
  await expect(table.getByRole("row").nth(1)).toContainText("issues");
  await expect(
    table.getByRole("link", { name: "issues", exact: true }),
  ).toBeInViewport();
  await expect(table.getByText("1 次报错", { exact: true })).toBeInViewport({
    ratio: 1,
  });
  await expect(table.getByText("最近调用", { exact: true })).toBeInViewport({
    ratio: 1,
  });
  await expect(page.getByText("3 个服务", { exact: true })).toBeVisible();
  await expect(page.getByText("1 个调用数未知")).toBeVisible();
  await expect(
    table.getByRole("row").filter({ hasText: "files" }),
  ).toContainText("未见调用");
  await expect(
    table.getByRole("row").filter({ hasText: "files" }),
  ).toContainText("配置已禁用");
  await expect(
    table.getByRole("row").filter({ hasText: "issues" }),
  ).toContainText("未读到本机配置");
  expect(
    await page.evaluate(() =>
      window.scopeQueries.filter((q) => q.feature === "mcp-plugin"),
    ),
  ).toHaveLength(0);
  await page.getByRole("tab", { name: "插件记录" }).click();
  await expect(page.getByText(/暂时没有可读的工具调用/)).toBeVisible();
  await expect(page.getByText(/记录不完整或已过期/)).toBeVisible();
  await expect(page.getByText(/全部事实|逐响应|写入报告/)).toHaveCount(0);
  await page.getByRole("combobox", { name: "插件记录类型" }).click();
  await page.getByRole("option", { name: "服务与工具清单" }).click();
  await page.getByRole("row").filter({ hasText: "Plugin Notes" }).click();
  await expect(page.getByText(/目录工具：new_note/)).toBeVisible();
  await page.getByRole("tab", { name: "服务目录" }).click();
  await expect(
    table.getByRole("link", { name: "issues", exact: true }),
  ).toBeInViewport();
});

test("MCP 从完整工具列表搜索并进入筛选，支持切换工具、查看报错和恢复原搜索", async ({
  page,
}) => {
  await page.goto(path + "#/mcp");
  const search = page.getByRole("textbox", { name: "搜索 MCP" });
  await search.fill("ARCHIVE");
  await page
    .getByRole("link", { name: "查看 issues 的 archive_issue 调用" })
    .click();
  await expect(page).toHaveURL(/tool=c{64}/);
  await expect(
    page.getByRole("button", { name: "调用详情 · archive_issue" }),
  ).toBeVisible();
  await page.getByLabel("筛选 MCP 工具", { exact: true }).click();
  await page.getByLabel("搜索工具", { exact: true }).fill("get_");
  await page.getByRole("option", { name: /get_issue/ }).click();
  await expect(page).toHaveURL(/tool=d{64}/);
  await expect(
    page.getByRole("button", { name: "调用详情 · get_issue" }),
  ).toBeVisible();
  await page.getByRole("button", { name: "返回 MCP 列表" }).click();
  await expect(search).toHaveValue("ARCHIVE");
  await page.getByRole("link", { name: "查看 issues 的 1 次报错" }).click();
  await expect(page).toHaveURL(/outcome=error/);
  await expect(
    page.getByRole("button", { name: "调用详情 · archive_issue" }),
  ).toBeVisible();
  expect(
    await page.evaluate(
      () =>
        window.scopeQueries.filter((q) => q.feature === "mcp").at(-1)?.query,
    ),
  ).toMatchObject({ outcome: "error", service: "a".repeat(64) });
  await page.getByRole("button", { name: "清除调用筛选" }).click();
  await expect(page).not.toHaveURL(/outcome=|tool=/);
});

test("MCP 仅配置服务直接显示配置，清除筛选后能重新找到其他服务", async ({
  page,
}) => {
  await page.goto(path + "#/mcp");
  await page.getByRole("combobox", { name: "筛选服务" }).click();
  await page.getByRole("option", { name: "未见调用" }).click();
  await expect(
    page.getByRole("link", { name: "search", exact: true }),
  ).toHaveCount(0);
  await page.getByRole("link", { name: "files", exact: true }).click();
  await expect(page.getByRole("tab", { name: /配置来源/ })).toHaveAttribute(
    "aria-selected",
    "true",
  );
  await expect(
    page.getByText("/sample/.claude.json", { exact: true }),
  ).toBeVisible();
  await page.getByRole("button", { name: "返回 MCP 列表" }).click();
  await page.getByRole("button", { name: "重置筛选" }).click();
  await expect(
    page.getByRole("link", { name: "issues", exact: true }),
  ).toBeVisible();
});

test("MCP 直达不支持工具记录的插件时明确缺失，仍能切换回本机目录", async ({
  page,
}) => {
  await page.goto(path + "&unsupported#/mcp?agent=example%3Adesktop");
  await expect(page.getByText(/来源插件未提供 MCP/)).toBeVisible();
  await page.getByRole("tab", { name: "服务目录" }).click();
  await expect(
    page.getByRole("link", { name: "issues", exact: true }),
  ).toBeVisible();
});
