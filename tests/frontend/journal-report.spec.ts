import { expect, test } from "@playwright/test";
import type {} from "./fixtures/tables/plugin-platform";

const notes =
  "/tests/frontend/tables.html?mode=workspace&platform&consumers&reportJournal#/extensions/org.example.platform-fixture/notes";

test("报告展示插件布局，预览与离线导出均隔离不受信任的内容", async ({
  page,
}) => {
  const external: string[] = [];
  page.on("request", (request) => {
    if (request.url().includes("invalid.example")) external.push(request.url());
  });
  await page.goto(notes);
  await page.getByRole("button", { name: "图文报告" }).click();
  const report = page.getByRole("region", { name: "活动洞察报告" });
  await expect(
    report.getByRole("heading", { name: "插件提供的分析" }),
  ).toBeVisible();
  await expect(report.locator(".fixture-layout")).toHaveCSS("display", "grid");
  await expect(report.locator(".fixture-layout")).toHaveCSS(
    "position",
    "static",
  );
  await expect(report.locator(".passive")).toHaveCSS("font-weight", "700");
  await expect(report.locator(".jr-trend b")).toHaveText(["3", "5", "10"]);
  await expect(report.locator(".jr-projects b")).toHaveText(["6", "3", "1"]);
  await expect(report.locator("img,script,a,iframe")).toHaveCount(0);
  await page.getByRole("button", { name: "导出 HTML" }).click();
  await expect(page.getByText("已保存离线 HTML 报告。")).toBeVisible();
  const saved = await page.evaluate(() => window.savedReport);
  expect(saved?.dateKey).toBe("2026-12-12");
  expect(saved?.body).toContain("<strong>没有日期的放在最后</strong>");
  expect(saved?.body).toContain("&lt;img src=x&gt;");
  expect(external).toEqual([]);
  expect(saved?.body).toContain("display:grid");
  expect(saved?.body).not.toMatch(/position|:host|onclick|alert\(/);
  expect(saved?.body).not.toMatch(
    /<script|invalid\.example|file:\/\/\/|<img|应用窗口|log-0.md|导出 HTML/,
  );
  await page.getByRole("button", { name: "返回笔记" }).click();
  await expect(
    page.getByRole("button", { name: "复制", exact: true }),
  ).toBeVisible();
});

test("本地图片随本次导出内嵌，切换笔记清除配图，旧记录不补造分组", async ({
  page,
}) => {
  await page.goto(notes);
  await page.getByRole("button", { name: "图文报告" }).click();
  const picker = page.locator('input[aria-label="选择报告配图"]');
  const report = page.getByRole("region", { name: "活动洞察报告" });
  await picker.setInputFiles({
    name: "test.svg",
    mimeType: "image/svg+xml",
    buffer: Buffer.from("<svg></svg>"),
  });
  await expect(page.getByText(/请选择 8 MiB/)).toBeVisible();
  const png = await page.evaluate(() => {
    const canvas = document.createElement("canvas");
    return canvas.toDataURL("image/png").split(",")[1];
  });
  const add = () =>
    picker.setInputFiles({
      name: "secret-source.png",
      mimeType: "image/png",
      buffer: Buffer.from(png, "base64"),
    });
  await add();
  await expect(report.locator("img")).toHaveAttribute(
    "src",
    /^data:image\/jpeg;base64,/,
  );
  await page.getByRole("button", { name: "移除配图" }).click();
  await expect(report.locator("img")).toHaveCount(0);
  await add();
  await expect(report.locator("img")).toHaveCount(1);
  await page.getByRole("button", { name: "导出 HTML" }).click();
  await expect(page.getByText("已保存离线 HTML 报告。")).toBeVisible();
  const html = await page.evaluate(() => window.savedReport?.body);
  expect(html).toContain("data:image/jpeg;base64,");
  expect(html).not.toContain("secret-source");
  const tree = page.getByLabel("活动笔记时间树").getByRole("navigation");
  await tree.getByRole("button", { name: /22:00/ }).click();
  await expect(report).toContainText("这篇笔记没有保存项目和事件明细");
  await expect(report.locator("img, .jr-projects")).toHaveCount(0);
  await expect(report.locator(".jr-trend b")).toHaveText(["3", "5"]);
  await tree.getByRole("button", { name: /18:00/ }).click();
  await expect(report).toContainText("当时未区分会话和网关请求");
  await expect(report.locator("figure")).toHaveCount(0);
});

test("旧版插件仍可复制原文，排版失败保留重试入口", async ({ page }) => {
  for (const option of ["legacyJournal", "failedDocument"]) {
    await page.goto(
      notes.replace("&reportJournal", "&reportJournal&" + option),
    );
    const article = page.getByRole("article", { name: "活动笔记内容" });
    await expect(article.locator("pre")).toContainText("## 相册 · 照片排序");
    await expect(article.getByRole("button", { name: "复制" })).toBeEnabled();
    await expect(article.locator("img,script,iframe")).toHaveCount(0);
    if (option === "legacyJournal") {
      await expect(
        article.getByRole("button", { name: "图文报告" }),
      ).toHaveCount(0);
    } else {
      await expect(article.getByRole("button", { name: "重试" })).toBeEnabled();
    }
  }
});
