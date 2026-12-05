import { expect, test } from "@playwright/test";

import { openEvidenceModel } from "./fixtures/model-directory";

test("official supplements distinguish JSON Schema, JSON mode and Claude Code context markers", async ({
  page,
}) => {
  await page.clock.install({ time: new Date("2026-10-26T04:00:00Z") });
  await page.goto("/tests/frontend/provider-model-evidence.html");
  await page
    .getByRole("button", { name: "读取全部模型目录", exact: true })
    .click();
  const flash = await openEvidenceModel(page, "deepseek-flash");
  await expect(flash("chat-completions")).toContainText("工具调用：支持");
  await expect(flash("chat-completions")).toContainText("结构化输出：不支持");
  await expect(flash("chat-completions")).toContainText("JSON 模式：支持");
  await expect(
    flash("messages").getByRole("link", { name: "输出格式" }),
  ).toHaveAttribute(
    "href",
    "https://api-docs.deepseek.com/guides/anthropic_api/",
  );
  const pro = await openEvidenceModel(page, "deepseek-v4-pro");
  await expect(pro("responses")).toContainText("结构化输出：支持");
  await expect(pro("messages")).toContainText("JSON 模式：未知");

  for (const id of ["deepseek-flash[1M]", "deepseek-v4-pro[1m]"]) {
    const channel = await openEvidenceModel(page, id);
    const alias = channel("messages");
    await expect(
      alias.getByText("1,000,000 Token", { exact: true }),
    ).toBeVisible();
    await expect(alias).toContainText("Claude Code 窗口；上游 1,048,576 Token");
    await expect(alias).toContainText("工具调用：未知");
    await expect(
      alias.locator("dl > div").filter({ hasText: "最大输出" }).locator("dd"),
    ).toHaveText("未知");
    await expect(
      alias.getByRole("link", { name: "Claude Code 上下文标记" }),
    ).toHaveAttribute(
      "href",
      "https://code.claude.com/docs/en/model-config#context-window-and-auto-compaction",
    );
    for (const protocol of ["chat-completions", "responses"])
      await expect(
        channel(protocol)
          .locator("dl > div")
          .filter({ hasText: "上下文" })
          .locator("dd"),
      ).toHaveText("未知");
  }
  const unknown = await openEvidenceModel(page, "unknown[1M]");
  await expect(
    unknown("messages")
      .locator("dl > div")
      .filter({ hasText: "上下文" })
      .locator("dd"),
  ).toHaveText("未知");
  await page.setViewportSize({ width: 720, height: 800 });
  await page.evaluate(() => document.documentElement.classList.add("dark"));
  const marker = await openEvidenceModel(page, "deepseek-flash[1M]");
  const sourceLink = marker("messages").getByRole("link", {
    name: "Claude Code 上下文标记",
  });
  await sourceLink.focus();
  await expect(sourceLink).toBeInViewport();
  expect(
    await page.evaluate(
      () => document.documentElement.scrollWidth <= innerWidth,
    ),
  ).toBe(true);

  // A catalog left open beyond the review period loses only the supplemental values.
  await page.clock.setSystemTime(new Date("2026-11-09T04:00:00Z"));
  await page.getByRole("button", { name: "刷新用量", exact: true }).click();
  await expect(
    marker("messages")
      .locator("dl > div")
      .filter({ hasText: "上下文" })
      .locator("dd"),
  ).toHaveText("未知");
  await openEvidenceModel(page, "deepseek-flash");
  await expect(flash("chat-completions")).toContainText("工具调用：未知");
  await expect(flash("chat-completions")).toContainText("官方资料已过期");
  await expect(
    flash("chat-completions").getByText("1,048,576 Token", { exact: true }),
  ).toBeVisible();
});
