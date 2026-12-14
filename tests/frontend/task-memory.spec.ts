import { test, expect } from "@playwright/test";

test("自动整理和注入分别授权，可在项目上暂停", async ({ page }) => {
  await page.goto("/tests/frontend/task-memory.html");
  const button = (name: string) =>
    page.getByRole("button", { name, exact: true });
  await button("配置自动化").click();
  async function choose(name: string, label: string) {
    await button("展开" + name).click();
    await page.getByRole("option", { name: new RegExp(label) }).click();
  }
  await choose("记忆项目", "Demo");
  await expect(button("检查授权范围")).toBeDisabled();
  const boxes = page
    .getByRole("group", { name: "允许参与的 Agent" })
    .getByRole("checkbox");
  await boxes.nth(0).click();
  await boxes.nth(1).click();
  await choose("整理模型服务", "Local Model");
  await expect(button("检查授权范围")).toBeEnabled();
  await page
    .getByRole("checkbox", { name: "跨 Agent 自动注入相关上下文" })
    .click();
  await expect(button("检查授权范围")).toBeDisabled();
  await choose("接收上下文的模型服务", "Local Model");
  await button("检查授权范围").click();
  await expect(page.getByRole("alert")).toContainText("产生费用");
  await expect(page.getByRole("alert")).toContainText("回退");
  await expect(
    page.getByText(/动态路由.*a\.example.*b\.example/),
  ).toBeVisible();
  await button("返回修改").click();
  await expect(button("暂停")).toHaveCount(0);
  await button("检查授权范围").click();
  await button("确认授权并整理").click();
  await expect(page.getByText(/已整理 1 项自动记忆/)).toBeVisible();
  await button("暂停").click();
  await expect(page.getByText(/已暂停该项目/)).toBeVisible();
  await expect(button("暂停")).toHaveCount(0);
});

test("从会话补选其他 Agent，核对内容后仅保存选中的新决定", async ({ page }) => {
  await page.goto("/tests/frontend/task-memory.html?from=claude");
  const button = (name: string) =>
    page.getByRole("button", { name, exact: true });
  await expect(button("移除 初始需求")).toBeVisible();
  await button("在本机提取候选").click();
  await page.getByLabel("任务标题").fill("对账");
  await expect(button("确认保存")).toBeDisabled();
  await page.getByLabel("保留 请导出账单").click();
  const field = page.getByLabel("核对记忆内容").first();
  await field.fill("账单");
  await field.pressSequentially("2026");
  await expect(field).toHaveValue("账单2026");
  await button("重新选会话").click();
  await page.getByLabel("选择 格式更改").click();
  await expect(page.getByText(/已选 2 \/ 8/)).toBeVisible();
  await expect(page.getByText(/已选 0 \/ 2 项/)).toHaveCount(0);
  await button("在本机提取候选").click();
  await expect(field).toHaveValue("账单2026");
  await page.getByLabel("保留 改为 JSON").click();
  await button("仅看已选").click();
  await expect(page.getByLabel("核对记忆内容")).toHaveCount(2);
  await button("确认保存").click();
  const preview = page.getByLabel("交接预览");
  await expect(preview).toContainText("账单2026");
  await expect(preview).toContainText("改为 JSON");
  await expect(preview).not.toContainText("CSV");
  await expect(page.locator('a[href*="opencode?anchor=ev2"]')).toHaveCount(1);
  await page.context().grantPermissions(["clipboard-read", "clipboard-write"]);
  await button("复制交接摘要").click();
  await expect(page.getByText("已复制交接摘要。")).toBeVisible();
  await expect
    .poll(() => page.evaluate(() => navigator.clipboard.readText()))
    .toBe("账单2026\n改为 JSON");
  await button("授权并导出连接").click();
  await expect(button("授权并导出连接")).toBeEnabled();
  await expect(page.getByText(/连接文件已保存/)).toHaveCount(0);
  await button("忘记此任务").click();
  await button("取消").click();
  await expect(preview).toBeVisible();
  await button("忘记此任务").click();
  await button("确认忘记").click();
  await expect(button("整理会话")).toBeVisible();
});
