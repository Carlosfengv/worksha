import { expect, test } from "@playwright/test";
import { golfIds } from "./session-project-fixture";
import type {} from "./session-navigation-harness";
import type {} from "./requests-harness";

test("sessions search all pages and select a directory by identity", async ({
  page,
}) => {
  await page.goto("/tests/frontend/session-navigation.html");
  const input = page.getByRole("combobox", { name: "筛选会话项目" });
  await page.getByRole("button", { name: "展开项目筛选" }).click();
  await expect(page.getByRole("option", { name: /golf/ })).toHaveCount(0);
  await page.getByRole("button", { name: "加载更多项目" }).click();
  const golf = page.getByRole("option", { name: /golf/ });
  await expect(golf).toHaveCount(2);
  await input.fill("missing");
  await expect(page.getByText("没有匹配的项目")).toBeVisible();
  await expect(page.getByRole("option")).toHaveCount(0);
  await input.fill("offline");
  await expect(page.getByText("项目读取失败")).toBeVisible();
  await input.fill("slow");
  await input.fill("GOLF");
  await expect(golf).toHaveCount(2);
  await input.fill("/fixture/1/golf");
  await expect(golf).toHaveCount(1);
  await golf.click();
  await expect(input).toHaveValue("golf");
  await expect(input).toHaveAttribute("title", "/fixture/1/golf");
  await expect
    .poll(() => page.evaluate(() => window.sessionNav.queries.at(-1)?.project))
    .toBe(golfIds[1]);
  await page.getByRole("button", { name: "清除项目筛选" }).click();
  await expect
    .poll(() => page.evaluate(() => window.sessionNav.queries.at(-1)?.project))
    .toBeUndefined();
});

test("project activation filters both request and tool rows without opening details", async ({
  page,
}) => {
  await page.goto(
    "/tests/frontend/requests.html?projects=1#/requests?range=all&agent=codex-cli",
  );
  const table = page.getByRole("region", { name: "调用日志表" });
  const input = page.getByRole("combobox", { name: "调用日志项目" });
  const buttons = table.getByRole("button", { name: "按项目筛选 golf" });
  await expect(buttons).toHaveCount(3);
  await expect(table.getByRole("button", { name: /项目已隐藏/ })).toHaveCount(
    0,
  );
  await table
    .getByRole("row")
    .filter({ hasText: "fixture-exec" })
    .getByRole("button", { name: "按项目筛选 golf" })
    .click();
  await expect(input).toHaveValue("golf");
  await expect(input).toHaveAttribute("title", "/fixture/1/golf");
  await expect(buttons).toHaveCount(2);
  await expect(page.getByLabel("调用详情", { exact: true })).toHaveCount(0);
  await expect
    .poll(() => page.evaluate(() => window.requestQueries.at(-1)?.project))
    .toBe(golfIds[1]);
  await expect(page).toHaveURL(/agent=codex-cli/);
  await input.fill("fixture/0/golf");
  await page.getByRole("option", { name: /fixture\/0\/golf/ }).click();
  await expect(buttons).toHaveCount(1);
  await expect(table).not.toContainText("fixture-exec");
  await expect
    .poll(() => page.evaluate(() => window.requestQueries.at(-1)?.project))
    .toBe(golfIds[0]);
  await page.getByRole("button", { name: "清除项目筛选" }).click();
  await expect(buttons).toHaveCount(3);
  await buttons.nth(1).press("Enter");
  await expect(input).toHaveAttribute("title", "/fixture/0/golf");
  await expect(page.getByLabel("调用详情", { exact: true })).toHaveCount(0);
});
