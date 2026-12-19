import { test, expect } from "@playwright/test";

test("Antigravity CLI 额度和状态独立按需读取，已过期额度不显示旧值", async ({
  page,
}) => {
  await page.goto("/tests/frontend/antigravity.html");
  const quota = page.getByRole("region", { name: "CLI 额度" });
  const status = page.getByRole("region", { name: "CLI 状态" });
  const calls = () =>
    page.evaluate(() => Reflect.get(window, "cliReads") as string[]);
  await expect(quota).toBeVisible();
  expect(await calls()).toEqual([]);
  await quota.getByRole("button").click();
  await expect(quota).toContainText("剩余 89.2%");
  await expect(quota).toContainText("余量未知");
  await expect(quota).toContainText("剩余 0 次");
  await expect(quota).toContainText("已到重置时间");
  await expect(quota).not.toContainText("剩余 90%");
  await expect(quota).toContainText("已停用");
  expect(await calls()).toEqual(["quota"]);
  await status.getByRole("button").click();
  await expect(status).toContainText("6.91%");
  await expect(status).toContainText("运行中的子代理2");
  await expect(status).toContainText("参考费用");
  expect(await calls()).toEqual(["quota", "status"]);
});

test("按模型加权统计本页有完整缓存字段的回复，缺失和零分母保持未知", async ({
  page,
}) => {
  await page.goto("/tests/frontend/antigravity.html");
  const summary = page.getByRole("region", { name: "本页回复用量" });
  await expect(summary).toContainText("1,135 Token");
  await expect(summary).toContainText("54%（2/3）");
  await expect(summary).toContainText("未知（0/1）");
  await expect(page.getByText("较上条回复下降 40 个百分点")).toBeVisible();
  await expect(page.getByText("已切换模型")).toBeVisible();
});

test("过期和撤权不显示本地状态数据", async ({ page }) => {
  for (const mode of ["stale", "denied"]) {
    await page.goto("/tests/frontend/antigravity.html?" + mode);
    const status = page.getByRole("region", { name: "CLI 状态" });
    await status.getByRole("button").click();
    await expect(status).toContainText(
      mode === "stale" ? "已过期" : "来源授权已经变化",
    );
    await expect(status).not.toContainText("6.91");
  }
});

test("按端汇总与本页趋势分开，按需分页核对 CLI 历史，规则只显示纯文本", async ({
  page,
}) => {
  await page.goto("/tests/frontend/antigravity.html");
  await expect(page.getByText("35,000", { exact: true })).toBeVisible();
  await expect(
    page.getByText(/正文按需加载，每页最多 40 条记录/),
  ).toBeVisible();
  await expect(
    page.getByRole("region", { name: "模型用量趋势" }),
  ).toContainText("较上次 -830 Token");
  await expect(page.getByText(/本轮已记录 2 次调用/)).toContainText(
    "1,070 Token",
  );
  await page.getByRole("button", { name: "核对 CLI 历史目录" }).click();
  await expect(page.getByText(/当前快照匹配 2 条，未匹配 1 条/)).toBeVisible();
  await page.getByRole("button", { name: "选择规则文件预览" }).click();
  await expect(page.locator("pre")).toHaveText("<strong>Plain text</strong>");
  await page.getByRole("button", { name: "关闭预览" }).click();
  await expect(page.locator("pre")).toHaveCount(0);
});
test("原生历史只展示已授权的会话统计，不提供桥接或 CLI 读取入口", async ({
  page,
}) => {
  await page.goto("/tests/frontend/antigravity.html?native");
  await expect(page.getByText("35,000", { exact: true })).toBeVisible();
  await expect(
    page.getByRole("button", { name: "核对 CLI 历史目录" }),
  ).toHaveCount(0);
  await expect(
    page.getByRole("button", { name: "选择规则文件预览" }),
  ).toHaveCount(0);
});

test("App 与 IDE 不显示 CLI 控件，未授权和过期状态不展示统计", async ({
  page,
}) => {
  for (const client of ["app", "ide"]) {
    await page.goto("/tests/frontend/antigravity.html?client=" + client);
    await expect(page.getByText("35,000", { exact: true })).toBeVisible();
    await expect(
      page.getByRole("button", { name: /额度|本地状态|历史目录/ }),
    ).toHaveCount(0);
  }
  for (const mode of ["limited", "stale"]) {
    await page.goto("/tests/frontend/antigravity.html?" + mode);
    await expect(
      page.getByText(/授权统一展示后|快照尚未就绪或已过期/),
    ).toBeVisible();
    await expect(page.getByText("35,000", { exact: true })).toHaveCount(0);
  }
});
