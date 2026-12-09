import { expect, type Page } from "@playwright/test";

export async function openActivityTopology(page: Page) {
  const trigger = page.getByRole("button", {
    name: "分发拓扑、流向速率与可用模型快览",
    exact: true,
  });
  await expect(trigger).toBeVisible();
  if ((await trigger.getAttribute("aria-expanded")) !== "true") {
    await trigger.click();
  }
  await expect(trigger).toHaveAttribute("aria-expanded", "true");
}

export async function openAgentHistory(page: Page) {
  const trigger = page.getByRole("button", {
    name: "Agent 连接与历史指标",
    exact: true,
  });
  await expect(trigger).toBeVisible({ timeout: 10000 });
  if ((await trigger.getAttribute("aria-expanded")) !== "true")
    await trigger.click();
}

export async function openRecentActivities(page: Page) {
  await page.getByRole("tab", { name: /^近期活动/ }).click();
}
