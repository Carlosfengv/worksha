import { expect, test, type Page } from "@playwright/test";

async function open(page: Page, mode = "ready") {
  await page.goto(
    "/tests/frontend/tables.html?mode=agents&antigravity&inventory=" +
      mode +
      "#/agents",
  );
  const list = page.getByRole("region", { name: "Agent 列表", exact: true });
  await expect(list.getByText("安装与版本")).toBeVisible();
  const row = (name: string) =>
    list.getByRole("row").filter({
      has: page.getByRole("link", { name: "详情 " + name, exact: true }),
    });
  return {
    list,
    row,
    events: () =>
      page.evaluate(() => Reflect.get(window, "installationEvents")),
  };
}

test("按实际安装区分 CLI、桌面端、内嵌副本和会话来源", async ({ page }) => {
  const { row, events } = await open(page);
  const cli = row("Claude Code CLI");
  await expect(cli).toContainText("已安装");
  await expect(cli).toContainText("2.1.300");
  await expect(cli).not.toContainText("1.0.58");
  await expect(row("Claude Code 桌面端")).toContainText("未安装");
  await expect(row("Codex CLI")).toContainText("随应用安装");
  await expect(row("Codex CLI")).toContainText("0.166.0");
  await expect(row("Codex CLI")).not.toContainText("26.1209.0");
  await expect(row("Codex 桌面端")).toContainText("在应用内更新");
  await expect(row("OpenCode CLI")).toContainText("安装异常");
  await expect(row("Hermes Agent")).toContainText("版本未知");
  await expect(row("DeepSeek Harness 桌面端")).toContainText("预发布版");
  await expect(row("Antigravity App")).toContainText("2.40.0");
  await expect(row("Antigravity CLI")).toContainText("未安装");
  expect(await events()).toEqual([]);
  await row("Antigravity CLI")
    .getByRole("button", { name: "安装", exact: true })
    .click();
  await expect(page.getByLabel("版本变更预览")).toContainText("1.5.30");
  expect(await events()).toEqual(["preview:antigravity:null:1.5.30"]);
});

test("过期后只查一次，用户确认更新才应用，列表同步首选版本", async ({
  page,
}) => {
  const { row, events } = await open(page, "stale");
  const cli = row("Claude Code CLI");
  await cli.getByRole("button", { name: "更新至 2.1.310" }).click();
  const dialog = page.getByRole("dialog");
  await expect(dialog.getByLabel("版本变更预览")).toContainText("2.1.310");
  expect(await events()).toEqual([
    "check:claude",
    "preview:claude:preferred:2.1.310",
  ]);
  await dialog.getByRole("button", { name: "确认升级" }).click();
  await expect(dialog).toContainText("已复核并保存");
  await dialog.getByRole("button", { name: "返回列表" }).click();
  await expect(dialog).toHaveCount(0);
  await expect(cli).toContainText("2.1.310");
  await expect(cli).not.toContainText("更新至");
  expect(await events()).toEqual([
    "check:claude",
    "preview:claude:preferred:2.1.310",
    "apply:claude",
  ]);
});

test("查新失败保留本机版本，手动重试不查未安装产品", async ({ page }) => {
  const { row, events } = await open(page, "offline");
  const cli = row("Claude Code CLI");
  await expect(cli).toContainText("查新失败");
  await expect(cli).toContainText("2.1.300");
  await expect(cli).not.toContainText("更新至");
  await page.getByRole("button", { name: "检查更新", exact: true }).click();
  await expect
    .poll(events)
    .toEqual([
      "check:claude",
      "check:claude",
      "check:codex",
      "check:antigravity",
      "check:dsh",
    ]);
});

test("检视器和列表使用同一份安装版本，侧栏展开后仍可定位更新", async ({
  page,
}) => {
  await page.setViewportSize({ width: 1440, height: 900 });
  const { list, row, events } = await open(page);
  const cli = row("Claude Code CLI");
  await cli.press("Enter");
  const inspector = page.getByRole("complementary", {
    name: "Agent 详情检视器",
  });
  await expect(inspector.getByText("2.1.300", { exact: true })).toBeVisible();
  await expect(inspector.getByText("已安装", { exact: true })).toBeVisible();
  await expect(
    cli.getByRole("button", { name: "更新至 2.1.310" }),
  ).toBeInViewport();
  await expect(list.getByText("安装与版本")).toBeInViewport();
  expect(await events()).toEqual([]);
});

test("清单请求失败时不能误报未安装", async ({ page }) => {
  const { list } = await open(page, "error");
  await expect(page.getByText("未能读取本机安装")).toBeVisible();
  await expect(list).not.toContainText("未安装");
  await expect(list).not.toContainText("更新至");
});
