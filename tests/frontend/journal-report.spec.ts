import { expect, test } from "@playwright/test";
import type {} from "./fixtures/tables/plugin-platform";

const notes =
  "/tests/frontend/tables.html?mode=workspace&platform&consumers&reportJournal#/extensions/org.example.platform-fixture/notes";

test("日周月回顾分开阅读，修改自动周期与手动补上月互不影响", async ({
  page,
}) => {
  await page.goto(notes.replace("&reportJournal", "&multiJournal"));
  const periods = page.getByRole("group", { name: "回顾周期" });
  const tab = (name: string) =>
    periods.getByRole("button", { name, exact: true });
  await expect(tab("日报")).toHaveAttribute("aria-pressed", "true");
  await expect(page.locator("#journal-range")).toContainText("今天到现在");
  await tab("周报").click();
  await expect(page.getByRole("article")).toContainText("笔记正文 21:00");
  await tab("月报").click();
  await expect(page.getByRole("article")).toContainText("笔记正文 20:00");
  await page
    .getByRole("group", { name: "同一时段的笔记" })
    .getByRole("button", { name: "日报" })
    .click();
  await expect(tab("日报")).toHaveAttribute("aria-pressed", "true");
  await tab("月报").click();
  await expect(page.getByRole("article")).toContainText("笔记正文 20:00");
  await page.getByRole("button", { name: "插件设置" }).click();
  const settings = page.getByRole("region", { name: "自动整理" });
  await expect(settings.getByRole("checkbox", { checked: true })).toHaveCount(
    4,
  );
  await settings.getByRole("checkbox", { name: "小时报" }).click();
  await settings.getByRole("button", { name: "保存周期" }).click();
  await expect(
    settings.getByRole("button", { name: "保存周期" }),
  ).toBeDisabled();
  await expect(
    settings.getByRole("checkbox", { name: "小时报" }),
  ).not.toBeChecked();
  await page.getByRole("button", { name: "关闭", exact: true }).last().click();
  await expect(tab("月报")).toHaveAttribute("aria-pressed", "true");
  await page.locator("#journal-range").click();
  await page.getByRole("option", { name: "上月" }).click();
  await page.getByRole("button", { name: "立即整理" }).click();
  await expect
    .poll(() => page.evaluate(() => window.journalRun))
    .toMatchObject({ cadence: "monthly", previous: true });
  await expect(
    page.getByText(/本次未调用模型，也没有保存新笔记/),
  ).toBeVisible();
  await expect(page.getByRole("article")).toContainText("笔记正文 20:00");
  await tab("日报").click();
  await expect(page.getByText(/本次未调用模型/)).toHaveCount(0);
  await expect(page.getByText(/自动整理\s*日报 · 周报 · 月报/)).toBeVisible();
});

test("导出取消和保存失败不报成功，重试后显示实际编号文件名", async ({
  page,
}) => {
  await page.goto(
    notes.replace("&reportJournal", "&reportJournal&exportRetry"),
  );
  await page.getByRole("button", { name: "图文报告" }).click();
  const save = page.getByRole("button", { name: "导出 HTML" });
  await save.click();
  await expect(save).toBeEnabled();
  await expect(page.getByText(/已保存离线 HTML|报告保存失败/)).toHaveCount(0);
  await save.click();
  await expect(page.getByText(/报告保存失败/)).toBeVisible();
  await save.click();
  await expect(page.getByText("未能确认报告是否已保存。")).toBeVisible();
  await expect(page.getByText(/\/private\/|已保存离线 HTML/)).toHaveCount(0);
  await save.click();
  await expect(
    page.getByText("已保存离线 HTML 报告「活动洞察-2026-12-12 (2).html」。"),
  ).toBeVisible();
  await expect(page.getByText(/未能确认报告|报告保存失败/)).toHaveCount(0);
});

test("只重试排版读取，按原时段重整须由用户发起且只发一次", async ({ page }) => {
  await page.goto(
    notes.replace(
      "&reportJournal",
      "&reportJournal&regenerateJournal&firstReadFails",
    ),
  );
  const note = page.getByRole("region", { name: "笔记正文" });
  await expect(note).toBeVisible();
  expect(await page.evaluate(() => window.journalDocumentReads)).toBe(2);
  expect(await page.evaluate(() => window.regenerationIds)).toBeUndefined();
  await page.getByRole("button", { name: "重新整理" }).click();
  await expect(note).toContainText("旧手机导入的照片还没试");
  expect(await page.evaluate(() => window.regenerationIds)).toEqual(["0"]);
});

test("交付项只用本机标签和操作，导出无操作标识，换篇不串用", async ({
  page,
}) => {
  await page.goto(notes.replace("&reportJournal", "&reportJournal&deliveries"));
  const note = page.getByRole("region", { name: "笔记正文" });
  const url = "https://github.com/team/album/commit/1b2c3d4";
  const html = note.getByRole("button", { name: "排序预览.html" });
  await expect(html).toHaveCount(1);
  await expect(note.getByText(/伪造/)).toHaveCount(0);
  await html.click();
  await note.getByRole("button", { name: "对照表.xlsx" }).click();
  await expect(page.getByText("文件已移动。")).toBeVisible();
  await note.getByRole("button", { name: url }).click();
  expect(await page.evaluate(() => window.openedDeliveries)).toEqual([
    "b".repeat(64),
    "c".repeat(64),
    "d".repeat(64),
  ]);
  await page.getByRole("button", { name: "图文报告" }).click();
  const report = page.getByRole("region", { name: "活动洞察报告" });
  await expect(report.getByRole("button", { name: url })).toBeVisible();
  await page.getByRole("button", { name: "导出 HTML" }).click();
  await expect(page.getByText(/已保存离线 HTML 报告/)).toBeVisible();
  const body = await page.evaluate(() => window.savedReport?.body);
  expect(body).toContain("排序预览.html");
  expect(body).toContain(url);
  expect(body).not.toMatch(/<button|data-delivery|onclick|伪造|[bcd]{64}/);
  await page.getByRole("button", { name: "返回笔记" }).click();
  const tree = page.getByLabel("活动笔记时间树").getByRole("navigation");
  await tree.getByRole("button", { name: /22:00/ }).click();
  await expect(note).toContainText("按拍摄时间排序");
  await expect(html).toHaveCount(0);
});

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
  await expect(
    page.getByText("已保存离线 HTML 报告「活动洞察-2026-12-12.html」。"),
  ).toBeVisible();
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
  await expect(page.getByText(/已保存离线 HTML 报告/)).toBeVisible();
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
    await expect(
      article.getByRole("button", { name: "重新整理" }),
    ).toBeDisabled();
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

test("会话配图单独授权，笔记和离线报告共用，切换和撤权后不残留", async ({
  page,
}) => {
  await page.goto(
    notes.replace("&reportJournal", "&reportJournal&sessionPictures"),
  );
  const article = page.getByRole("region", { name: "笔记正文" });
  await expect(article).toContainText("没有日期的放在最后");
  await expect(article.locator("img")).toHaveCount(0);
  const settings = page.getByRole("button", { name: "插件设置" });
  const dialog = page.getByRole("dialog", { name: "活动笔记设置" });
  await settings.click();
  const append = dialog.getByRole("button", { name: "添加图片目录" });
  await expect(append).toHaveCount(0);
  await dialog.getByRole("button", { name: "选择产物目录" }).click();
  await expect(dialog).toContainText("/approved/pictures");
  await expect(dialog).toContainText("已开启快照");
  await dialog
    .getByRole("button", { name: "关闭", exact: true })
    .last()
    .click();
  await expect(article.locator("img")).toHaveCount(1);
  await expect(
    article.getByRole("img", { name: "相册 · 产物截图 · 22:52" }),
  ).toHaveJSProperty("naturalWidth", 300);
  await page.getByRole("button", { name: "图文报告" }).click();
  await expect(
    page.getByText("导出含 1 张会话配图", { exact: true }),
  ).toBeVisible();
  await page.getByRole("button", { name: "导出 HTML" }).click();
  const saved = await page.evaluate(() => window.savedReport?.body);
  expect(saved).toContain("<figcaption>相册 · 产物截图 · 22:52</figcaption>");
  expect(saved?.match(/data:image\/jpeg;base64,/g)).toHaveLength(1);
  expect(saved).not.toMatch(/file:|approved\/pictures|data-session-image/);
  const tree = page.getByLabel("活动笔记时间树").getByRole("navigation");
  await tree.getByRole("button", { name: /22:00/ }).click();
  await expect(
    page.getByRole("region", { name: "活动洞察报告" }).locator("img"),
  ).toHaveCount(0);
  await tree.getByRole("button", { name: /23:00/ }).click();
  await page.getByRole("button", { name: "返回笔记" }).click();
  await expect(article.locator("img")).toHaveCount(1);
  await settings.click();
  await append.click();
  await expect(dialog).toContainText("/approved/brand");
  await expect(dialog).toContainText("/approved/pictures");
  await page.keyboard.press("Escape");
  await expect(article.locator("img")).toHaveCount(2);
  await expect(
    article.getByRole("img", { name: "相册 · 设计图 · 22:54" }),
  ).toHaveJSProperty("naturalWidth", 300);
  await settings.click();
  await dialog.getByRole("button", { name: "撤销全部读取并清除快照" }).click();
  await expect(dialog).not.toContainText("/approved/");
  await expect(append).toHaveCount(0);
  await expect(
    dialog.getByRole("button", { name: "选择产物目录" }),
  ).toBeVisible();
  await dialog
    .getByRole("button", { name: "关闭", exact: true })
    .last()
    .click();
  await expect(article).toContainText("没有日期的放在最后");
  await expect(article.locator("img")).toHaveCount(0);
});
