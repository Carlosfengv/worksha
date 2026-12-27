import { test, expect } from "@playwright/test";
import {
  compactNumber,
  chartColor,
  chartDash,
} from "../../src/shared/lib/format";
import { agentProducts } from "../../src/shared/types/agent";
import { summaryMoney } from "../../src/shared/lib/money";

test("summary formatting keeps unknown, actual zero and tiny nonzero money distinct", () => {
  expect(compactNumber(null)).toBe("未知");
  expect(compactNumber(0)).toBe("0");
  expect(compactNumber(1_400_000_000)).toBe("14亿");
  expect(summaryMoney(0, "USD")).toBe("0 USD");
  expect(summaryMoney(0.000000004, "USD")).toBe("< 0.0001 USD");
  expect(summaryMoney(1.722194, "USD")).toBe("1.72 USD");
  for (const agent of agentProducts)
    expect(chartColor(agent.id)).toMatch(/^var\(--chart-[1-5]\)$/);
  expect(chartColor("fixture-model")).toMatch(/^var\(--chart-[1-5]\)$/);
  expect(
    new Set(Array.from({ length: 6 }, (_, index) => chartDash(index))).size,
  ).toBe(6);
});

test("overview prioritizes live records and keyboard navigation while keeping history available", async ({
  page,
}) => {
  await page.setViewportSize({ width: 1280, height: 860 });
  await page.goto("/tests/frontend/tables.html?mode=activity#/overview");
  const table = page.getByRole("region", { name: "当前活动列表", exact: true });
  await expect(table.getByRole("combobox", { name: "每页条数" })).toHaveText(
    "5",
  );
  await expect(table.getByRole("row")).toHaveCount(6);
  await expect(table).toContainText("修复登录");
  const history = page.getByRole("tab", {
    name: "Agent 活动",
    exact: true,
  });
  await expect(history).toHaveAttribute("aria-selected", "false");
  await expect(
    page.getByRole("article", { name: "Claude Code CLI实时活动", exact: true }),
  ).not.toBeVisible();
  const task = table.getByRole("link", { name: "修复登录", exact: true });
  await task.focus();
  await page.keyboard.press("Enter");
  await expect(page).toHaveURL(/sessions\/claude%3Aa/);
});

test("native requests keep active filters and switch to analysis without losing filters", async ({
  page,
}) => {
  await page.setViewportSize({ width: 1280, height: 860 });
  await page.goto(
    "/tests/frontend/requests.html#/requests?range=all&source=native&agent=codex-cli",
  );
  const table = page.getByRole("region", { name: "调用日志表", exact: true });
  await expect(table.getByRole("row")).toHaveCount(41);
  await expect(
    page.getByRole("combobox", { name: "调用来源", exact: true }),
  ).toHaveText("原生");
  await expect(page.locator("[data-request-toolbar]")).toBeVisible();
  await page.getByRole("link", { name: "趋势与热力图", exact: true }).click();
  await expect(
    page.getByRole("region", { name: "请求趋势分析", exact: true }),
  ).toBeVisible();
  await expect(page).toHaveURL(/source=native/);
  await expect(page).toHaveURL(/agent=codex-cli/);
});

test("long MCP Agent lists stay inside their cells and comparisons open scoped detail", async ({
  page,
}) => {
  await page.setViewportSize({ width: 1280, height: 860 });
  await page.goto(
    "/tests/frontend/tables.html?mode=projects-page&longAgents=1#/mcp",
  );
  const table = page.getByRole("region", { name: "MCP 聚合列表", exact: true });
  const cell = table.getByRole("row").nth(1).getByRole("cell").nth(1);
  await expect(cell).toContainText("Claude 等 4 个");
  await expect(cell.locator("p")).toHaveAttribute(
    "title",
    /Claude Code CLI.*OpenCode Desktop/,
  );
  const overflow = await cell.evaluate((element) =>
    [...element.querySelectorAll("p")].some(
      (p) => p.scrollWidth > p.clientWidth + 1,
    ),
  );
  expect(overflow).toBe(false);
  await page.getByRole("tab", { name: "调用分析", exact: true }).click();
  await page
    .getByRole("region", { name: "MCP 调用排行", exact: true })
    .getByRole("button", { name: /^Fixture MCP/ })
    .click();
  await expect(
    page.getByRole("region", { name: "MCP 聚合详情", exact: true }),
  ).toBeVisible();
});

test("MCP directory opens details at the top and returns to the triggering service", async ({
  page,
}) => {
  await page.setViewportSize({ width: 720, height: 560 });
  await page.goto(
    "/tests/frontend/tables.html?mode=projects-page&longAgents=1#/mcp?days=7",
  );
  const directory = page.getByRole("tab", { name: "服务目录", exact: true });
  await expect(directory).toHaveAttribute("aria-selected", "true");
  const trigger = page.getByRole("link", {
    name: "Fixture MCP",
    exact: true,
  });
  await expect(trigger).toBeInViewport();
  await trigger.focus();
  await page.keyboard.press("Enter");
  await expect(
    page.getByRole("heading", { name: "Fixture MCP", exact: true }),
  ).toBeFocused();
  await page.keyboard.press("Tab");
  const back = page.getByRole("button", { name: "返回 MCP 列表", exact: true });
  await expect(back).toBeFocused();
  await page.keyboard.press("Enter");
  await expect(page).toHaveURL(/#\/mcp\?days=7$/);
  await expect(trigger).toBeFocused();
});

test("list titles and primary actions align at minimum width", async ({
  page,
}) => {
  await page.setViewportSize({ width: 720, height: 560 });
  const bounds = [];
  for (const { route, title, action } of [
    { route: "mcp", title: "MCP 工具目录", action: "重新读取 MCP 配置" },
    { route: "providers", title: "模型与供应商", action: "添加供应商" },
    {
      route: "model-services",
      title: "路由与网关",
      action: "新建路由组",
    },
    { route: "agents", title: "本机 Agents", action: "重新读取配置" },
  ]) {
    await page.goto(`/tests/frontend/tables.html?mode=shell#/${route}`);
    const heading = page.getByRole("heading", {
      name: title,
      exact: true,
      level: route === "model-services" ? 1 : 2,
    });
    const button = page.getByRole("button", { name: action, exact: true });
    await expect(heading).toBeInViewport();
    await expect(button).toBeInViewport();
    const titleBox = await heading.boundingBox();
    const actionBox = await button.boundingBox();
    expect(titleBox).not.toBeNull();
    expect(actionBox).not.toBeNull();
    expect(actionBox!.x).toBeGreaterThan(titleBox!.x);
    expect(Math.abs(actionBox!.y - titleBox!.y)).toBeLessThan(12);
    if (route === "model-services") {
      const tabs = page.getByRole("tablist", { name: "路由与网关工作区" });
      await expect(tabs).toBeInViewport();
      const tabBox = await tabs.boundingBox();
      expect(tabBox!.y).toBeGreaterThan(actionBox!.y + actionBox!.height);
      continue;
    }
    const bodyBox = await heading
      .locator("xpath=ancestor::*[@data-slot='page-body'][1]")
      .boundingBox();
    expect(bodyBox).not.toBeNull();
    bounds.push({ x: titleBox!.x - bodyBox!.x, y: titleBox!.y - bodyBox!.y });
  }
  for (const position of bounds.slice(1)) expect(position).toEqual(bounds[0]);
});

test("primary workspaces keep horizontal scrolling within tables at the minimum desktop width", async ({
  page,
}) => {
  await page.setViewportSize({ width: 720, height: 560 });
  for (const url of [
    "/tests/frontend/tables.html?mode=activity#/overview",
    "/tests/frontend/requests.html#/requests?range=all",
    "/tests/frontend/tables.html?mode=projects-page&longAgents=1#/mcp",
  ]) {
    await page.goto(url);
    await expect(page.getByRole("table").first()).toBeVisible();
    expect(
      await page.evaluate(
        () => document.documentElement.scrollWidth <= innerWidth,
      ),
    ).toBe(true);
  }
});
