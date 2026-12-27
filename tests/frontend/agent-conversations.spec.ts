import { expect, test } from "@playwright/test";
const path = "/tests/frontend/session-navigation.html";
test("未启用对话时保持只读，启用后允许新会话多轮发送", async ({ page }) => {
  await page.goto(path);
  await expect(page.getByText("会话与任务流", { exact: true })).toBeVisible();
  const start = page.getByRole("button", { name: "新建对话" });
  await expect(start).toHaveCount(0);
  await page.goto(path + "?dialogue");
  await start.click();
  const dialog = page.getByRole("dialog");
  await dialog.getByRole("button", { name: "选择项目目录" }).click();
  const message = dialog.getByRole("textbox", { name: "消息" });
  await message.fill("/command");
  await expect(
    dialog.getByRole("button", { name: "发送", exact: true }),
  ).toBeDisabled();
  await message.fill("第一条");
  await message.press("Meta+Enter");
  await expect(dialog.getByText("opencode:ses_demo 第 1 轮")).toBeVisible();
  await message.fill("第二条");
  await dialog.getByRole("button", { name: "发送", exact: true }).click();
  await expect(dialog.getByText("opencode:ses_demo 第 2 轮")).toBeVisible();
  await expect(dialog.getByText("第一条")).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(dialog).toHaveCount(0);
});
test("从原会话续聊，回执丢失后只查当前轮次", async ({ page }) => {
  await page.goto(path + "?dialogue&lost#/sessions/claude%3Asession-1");
  await page.getByRole("button", { name: "继续对话", exact: true }).click();
  const dialog = page.getByRole("dialog");
  await dialog.getByRole("button", { name: "核对并授权" }).click();
  await expect(
    dialog.getByText("Claude Code CLI", { exact: true }),
  ).toBeVisible();
  await dialog.getByRole("textbox").fill("下一轮");
  await dialog.getByRole("button", { name: "发送", exact: true }).click();
  await expect(dialog.getByRole("alert")).toContainText("回执丢失");
  await expect(
    dialog.getByRole("button", { name: "发送", exact: true }),
  ).toHaveCount(0);
  await dialog.getByRole("button", { name: "查询本轮" }).click();
  await expect(dialog.getByText("claude:session-1 第 1 轮")).toBeVisible();
});
test("网关入口须明确选择接收方，切换 Agent 不保留授权", async ({ page }) => {
  await page.goto(path + "?dialogue&gateway");
  await page.getByRole("button", { name: "新建对话" }).click();
  const dialog = page.getByRole("dialog");
  const next = dialog.getByRole("button", { name: "选择项目目录" });
  await expect(next).toBeDisabled();
  await dialog.getByRole("button", { name: /deepseek-flash/ }).click();
  await expect(next).toBeEnabled();
  await dialog.getByRole("button", { name: "Claude Code CLI" }).click();
  await expect(dialog.getByRole("alert")).toContainText("仅支持");
  await dialog.getByRole("button", { name: "OpenCode", exact: true }).click();
  await expect(next).toBeDisabled();
  await dialog.getByRole("button", { name: /deepseek-flash/ }).click();
  await next.click();
  await expect(
    dialog.getByText(/deepseek-flash · https:\/\/api\.deepseek\.com/),
  ).toBeVisible();
});
test("Claude 交接需主动带入文本并手动发送，排除工具内容", async ({ page }) => {
  await page.goto(
    path + "?dialogue&gateway&readerPages#/sessions/claude%3Asession-1",
  );
  await page.getByRole("button", { name: "继续对话", exact: true }).click();
  const dialog = page.getByRole("dialog");
  await expect(dialog.getByRole("alert")).toContainText("仅支持");
  await dialog.getByRole("button", { name: "转到 OpenCode" }).click();
  await dialog.getByRole("button", { name: /deepseek-flash/ }).click();
  await dialog.getByRole("button", { name: "核对新会话" }).click();
  const message = dialog.getByRole("textbox", { name: "消息" });
  await expect(message).toHaveValue("");
  await dialog.getByRole("button", { name: "带入对话摘录" }).click();
  await expect(message).toHaveValue(
    /Fixture prompt[\s\S]*Fixture assistant reply/,
  );
  await expect(message).not.toHaveValue(/input 2|result 2/);
  await expect(dialog.getByRole("log")).toHaveCount(0);
  await message.fill("只发送这条修改后的文本");
  await dialog.getByRole("button", { name: "发送", exact: true }).click();
  await expect(dialog.getByText("opencode:ses_handoff 第 1 轮")).toBeVisible();
  await expect(
    dialog.getByRole("button", { name: "查看新会话" }),
  ).toBeVisible();
});
