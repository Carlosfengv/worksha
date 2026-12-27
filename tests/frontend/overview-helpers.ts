import { expect, type Page } from "@playwright/test";

export async function openActivityTopology(page: Page) {
  const tab = page.getByRole("tab", {
    name: "分发拓扑",
    exact: true,
  });
  await expect(tab).toBeVisible();
  if ((await tab.getAttribute("aria-selected")) !== "true") {
    await tab.click();
  }
  await expect(tab).toHaveAttribute("aria-selected", "true");
}

export async function openAgentHistory(page: Page) {
  const tab = page.getByRole("tab", {
    name: "Agent 活动",
    exact: true,
  });
  await expect(tab).toBeVisible({ timeout: 10000 });
  if ((await tab.getAttribute("aria-selected")) !== "true") await tab.click();
}

export async function openRecentActivities(page: Page) {
  await page.getByRole("tab", { name: /^近期活动/ }).click();
}
