import { expect, test } from "@playwright/test";
import type {} from "./fixtures/tables/plugin-platform";
import { comparePoints } from "../../src/features/plugins/blocks/skill-comparison";
import type { SkillPoint } from "../../contracts/plugins/platform/types";

test("Skill 同轮多项只评价最终任务，跳过、改评、撤销与撤权", async ({
  page,
}) => {
  await page.goto(skillPage("taskOutcomes"));
  await expect(page.getByText("贡献已评")).toHaveCount(0);
  await expect(page.getByLabel("规则检查", { exact: true })).toHaveCount(0);
  await page
    .getByRole("button", { name: /查看 Claude Code 的 check-docs/ })
    .click();
  await expect(page.getByRole("tab", { name: "任务成果" })).toHaveAttribute(
    "aria-selected",
    "true",
  );
  const row = page.getByRole("row").filter({ hasText: "检查说明书" });
  await expect(row.getByText("manual.md")).toBeVisible();
  await row.press("Enter");
  const dialog = page.getByRole("dialog", { name: "检查说明书" });
  await expect(dialog.getByText(/无法拆分/)).toBeVisible();
  await expect(dialog.getByText(/报错后再次调用已返回/)).toBeVisible();
  await expect(
    dialog.getByText(/返回后有最终回复和 1 个文件改动/),
  ).toBeVisible();
  await expect(
    dialog.getByText("返回后有最终回复", { exact: true }),
  ).toBeVisible();
  await expect(
    dialog.getByRole("link", { name: "查看最终回复" }),
  ).toHaveAttribute("href", /reply-anchor/);
  await dialog.getByText(/其中 1 个改动多次/).click();
  await expect(dialog.getByRole("link", { name: "定位写入" })).toHaveAttribute(
    "href",
    /tool-write/,
  );
  await dialog.getByRole("button", { name: "跳过" }).click();
  const vote = (name: string) => row.getByRole("button", { name, exact: true });
  await expect(vote("撤销")).toHaveCount(0);
  await vote("满意").click();
  await expect(dialog).toHaveCount(0);
  await expect(vote("满意")).toHaveAttribute("aria-pressed", "true");
  await vote("不满意").click();
  await expect(vote("不满意")).toHaveAttribute("aria-pressed", "true");
  await page.getByRole("tab", { name: "使用概览" }).click();
  await expect(page.getByText("满意 0 · 不满意 1")).toBeVisible();
  await page.getByRole("tab", { name: "任务成果" }).click();
  await vote("撤销").click();
  await expect(vote("不满意")).toHaveAttribute("aria-pressed", "false");
  await page.getByRole("tab", { name: "执行明细" }).click();
  await row.press("Enter");
  await expect(page.getByRole("dialog")).toBeVisible();
  await expect(
    page.getByRole("button", { name: /添加回复反馈|添加文件反馈/ }),
  ).toHaveCount(0);
  await page.keyboard.press("Escape");
  await page.getByRole("tab", { name: "任务成果" }).click();
  await row.press("Enter");
  await page.evaluate(() => window.revokeFixtureSource());
  await expect(dialog).toHaveCount(0);
  await expect(page.getByText(/当前来源没有可用索引/)).toBeVisible();
  await expect(page.getByText("检查说明书")).toHaveCount(0);
});
test("Skill 暂无成果时不索取反馈，保留过程入口", async ({ page }) => {
  await page.goto(skillPage("taskOutcomes&noDelivery"));
  await page.getByRole("tab", { name: "任务成果" }).click();
  await expect(page.getByText(/暂时无需评价/)).toBeVisible();
  await expect(
    page.getByRole("button", { name: "满意", exact: true }),
  ).toHaveCount(0);
  await page.getByRole("button", { name: "查看执行明细" }).click();
  await expect(
    page.getByRole("row").filter({ hasText: "检查说明书" }),
  ).toBeVisible();
});
test("Skill 成果评价失败时允许重试，不预先标为已评", async ({ page }) => {
  await page.goto(skillPage("taskOutcomes&failSave"));
  await page.getByRole("tab", { name: "任务成果" }).click();
  const vote = page.getByRole("button", { name: "满意", exact: true });
  await vote.click();
  await expect(page.getByText(/未确认保存/)).toBeVisible();
  await expect(vote).toHaveAttribute("aria-pressed", "false");
  await vote.click();
  await expect(vote).toHaveAttribute("aria-pressed", "true");
});

const fixture = "/tests/frontend/tables.html?mode=workspace&platform";
const board = "#/extensions/org.example.platform-fixture/board";
const archive = "#/extensions/org.example.platform-fixture/archive";

test("后台安装、启用和卸载会同步侧栏，过期目录不能恢复旧入口", async ({
  page,
}) => {
  await page.goto(fixture + "&externalInstall#/overview");
  const nav = page.getByRole("navigation", { name: "观测" });
  const original = nav.getByRole("link", { name: "测试任务看板" });
  const added = nav.getByRole("link", { name: "新装活动笔记" });
  const reads = () => page.evaluate(() => window.platformCatalogReads);
  const change = (state: "installed" | "active" | "removed", hold = false) =>
    page.evaluate(
      ({ state, hold }) => window.changeInstalledPlatform!(state, hold),
      { state, hold },
    );
  await expect(original).toBeVisible();
  const initial = (await reads())!;
  await change("installed");
  await expect.poll(reads).toBe(initial + 1);
  await expect(added).toHaveCount(0);
  await change("active");
  await expect(added).toHaveAttribute(
    "href",
    "#/extensions/org.example.installed/notes",
  );
  await expect(original).toBeVisible();
  await change("installed");
  await expect.poll(reads).toBe(initial + 3);
  await expect(added).toHaveCount(0);
  await change("active", true);
  await expect.poll(reads).toBe(initial + 4);
  await change("removed");
  await expect.poll(reads).toBe(initial + 5);
  await page.evaluate(() => window.finishPlatformCatalog!());
  await expect(original).toBeVisible();
  await expect(added).toHaveCount(0);
});

test("Skill 基准只比较同条件已判定组，保留大整数差值与缺测", () => {
  const point = (
    group: string,
    candidate: boolean,
    verdict: SkillPoint["verdict"],
    tokens?: string,
  ): SkillPoint => ({
    group,
    candidate,
    verdict,
    tokens,
    comparable: true,
    targetId: "id",
    fingerprint: "fp",
    issues: [],
  });
  const points = [
    point("one", false, "pass", "9007199254740993"),
    point("one", true, "pass", "9007199254740994"),
    point("one", true, "fail"),
    point("two", false, "fail", "20"),
    point("two", true, "pass"),
    point("two", true, "unknown", "100000"),
    point("three", true, "pass"),
    point("three", false, "unknown"),
    point("four", false, "fail"),
    { ...point("four", true, "pass"), comparable: false },
  ];
  const result = comparePoints(points);
  expect(result.matched).toHaveLength(5);
  expect(result.pass).toEqual({ n: 2, value: 25 });
  expect(result.tokens).toEqual({ n: 1, value: 1 });
  const reversed = comparePoints(
    points.map((p) => ({ ...p, candidate: !p.candidate })),
  );
  expect(reversed.pass).toEqual({ n: 2, value: -25 });
  expect(reversed.tokens).toEqual({ n: 1, value: -1 });
  expect(result.duration).toEqual({ n: 0, value: null });
  expect([result.improved, result.regressed, result.variable]).toEqual([
    1, 1, 1,
  ]);
});

test("Skill 评测从调用加入样本、选择版本运行对照、保留过期报告并响应撤权", async ({
  page,
}) => {
  await page.goto(
    fixture + "&skills&insights&quality" + board.replace("/board", "/usage"),
  );
  await page.getByRole("row").filter({ hasText: "check-docs" }).press("Enter");
  await page.getByRole("button", { name: "评测与对照", exact: true }).click();
  await page.getByRole("button", { name: "从调用明细选样" }).click();
  await page.getByRole("row").filter({ hasText: "检查说明书" }).press("Enter");
  const dialog = page.getByRole("dialog", { name: "check-docs" });
  await dialog.getByText(/检查依据/).click();
  await expect(dialog.getByText(/本次贡献 · 直接采纳/)).toBeVisible();
  await dialog.getByRole("button", { name: "加入基准" }).click();
  await dialog.getByLabel("测试任务").fill("文档");
  await dialog.getByLabel("输入与环境").fill("默认");
  await dialog.getByLabel("手动标注版本").fill("v2");
  await dialog.getByRole("button", { name: "保存样本" }).click();
  await expect(
    dialog.getByRole("button", { name: "编辑基准样本" }),
  ).toBeVisible();
  await page.keyboard.press("Escape");
  await page.getByRole("button", { name: "评测与对照", exact: true }).click();
  await page.getByLabel("搜索基线版本", { exact: true }).click();
  await page.getByRole("option", { name: /v1/ }).click();
  await page.getByLabel("搜索候选版本", { exact: true }).click();
  await page.getByRole("option", { name: /v2/ }).click();
  const run = page.getByRole("button", { name: "生成对照报告" });
  await page.getByRole("checkbox", { name: /选择 文档 v1/ }).click();
  await expect(run).toBeDisabled();
  await page.getByRole("checkbox", { name: /选择 文档 v2/ }).click();
  await expect(page.getByText(/可比 1 组/)).toBeVisible();
  await run.click();
  await expect(page.getByText(/配对通过率变化 \+100 个百分点/)).toBeVisible();
  await page
    .getByRole("row")
    .filter({ hasText: "v2" })
    .getByRole("button", { name: "复查样本" })
    .click();
  await expect(dialog).toBeVisible();
  await dialog.getByRole("button", { name: "编辑基准样本" }).click();
  await expect(dialog.getByText(/移出后会隐藏 1 份/)).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(page.getByRole("region", { name: "基准报告" })).toBeVisible();
  await page.getByRole("button", { name: "编辑规则" }).click();
  await page.getByLabel("回合 Token 上限").fill("1000");
  await page.getByRole("button", { name: "保存并检查" }).click();
  await expect(page.getByText(/已过期 · 规则/)).toBeVisible();
  await page.getByRole("button", { name: "删除报告", exact: true }).click();
  await page.getByRole("button", { name: "确认删除报告" }).click();
  await expect(page.getByRole("region", { name: "基准报告" })).toHaveCount(0);
  await page.evaluate(() => window.revokeFixtureSource());
  await expect(page.getByText(/当前来源没有可用索引/)).toBeVisible();
  await expect(page.getByText(/手动/)).toHaveCount(0);
});

const skillPage = (params: string) =>
  fixture +
  "&skills&insights&quality&" +
  params +
  board.replace("/board", "/usage");

test("Skill 空列表切换全部时间，按来源下钻再返回不丢失原查询", async ({
  page,
}) => {
  await page.setViewportSize({ width: 1280, height: 860 });
  await page.goto(skillPage("emptyMonth"));
  await page.getByLabel("搜索 Skill").fill("docs");
  await page.getByRole("button", { name: "搜索", exact: true }).click();
  await page.getByRole("button", { name: "查看全部时间" }).click();
  await expect(page.getByText("评测通过率")).toHaveCount(0);
  await page.getByRole("button", { name: /查看 Claude Code 的/ }).click();
  await expect(page.getByLabel("Agent 来源")).toContainText("Claude Code");
  await expect(
    page.getByTitle("check-docs", { exact: true }).first(),
  ).toBeVisible();
  await expect(page.getByRole("tab", { name: "调用明细" })).toHaveAttribute(
    "aria-selected",
    "true",
  );
  const clear = await page
    .getByRole("button", { name: "清除限定" })
    .boundingBox();
  const agent = await page.getByLabel("Agent 来源").boundingBox();
  expect(
    clear &&
      agent &&
      (clear.x + clear.width <= agent.x || clear.y + clear.height <= agent.y),
  ).toBeTruthy();
  await expect(page.getByText("Codex 观测", { exact: true })).toHaveCount(0);
  await page.getByRole("button", { name: "评测与对照", exact: true }).click();
  await page.getByRole("button", { name: "返回使用矩阵" }).click();
  await expect(page.getByLabel("Agent 来源")).toContainText("全部 Agent");
  await expect(page.getByLabel("时间范围")).toContainText("全部时间");
  await expect(page.getByLabel("搜索 Skill")).toHaveValue("docs");
  await expect(page.getByText("check-docs", { exact: true })).toBeVisible();
});

for (const mode of [
  "feedback",
  "case",
  "clear",
  "staleRead",
  "failSave",
  "revoke",
  "revokeOnSave",
]) {
  test("Skill 判定筛选第二页的保存与过期恢复 " + mode, async ({ page }) => {
    await page.goto(skillPage("skillPages&" + mode));
    await page.getByRole("button", { name: /查看 Claude Code 的/ }).click();
    await page.getByLabel("规则检查", { exact: true }).click();
    await page.getByRole("option", { name: "通过", exact: true }).click();
    await page.getByRole("button", { name: "下一页" }).click();
    if (mode === "staleRead") {
      await expect(page.getByText(/记录已更新，已按原筛选/)).toBeVisible();
      await expect(
        page.getByRole("row").filter({ hasText: "检查说明书" }),
      ).toBeVisible();
      expect(await page.evaluate(() => window.staleSkillReads)).toBe(1);
      return;
    }
    await page
      .getByRole("row")
      .filter({ hasText: "第二页样本" })
      .press("Enter");
    const dialog = page.getByRole("dialog", { name: "check-docs" });
    if (mode === "case") {
      await dialog.getByRole("button", { name: "加入基准" }).click();
      await dialog.getByLabel("测试任务").fill("文档");
      await dialog.getByLabel("输入与环境").fill("默认");
      await dialog.getByLabel("手动标注版本").fill("v2");
      await dialog.getByRole("button", { name: "保存样本" }).click();
    } else if (mode === "clear") {
      await dialog
        .getByRole("button", { name: "修改本次 Skill 贡献反馈" })
        .click();
      await dialog.getByRole("button", { name: "清除评价" }).click();
    } else {
      await dialog
        .getByRole("button", { name: "添加本次 Skill 贡献反馈" })
        .click();
      await dialog.getByLabel("采纳情况", { exact: true }).click();
      await page.getByRole("option", { name: "未采纳" }).click();
      await dialog.getByLabel("反馈原因").fill("测试草稿");
      if (mode === "revoke") {
        await page.evaluate(() => window.revokeFixtureSource());
        await expect(dialog).toHaveCount(0);
        await expect(page.getByText(/当前来源没有可用索引/)).toBeVisible();
        return;
      }
      const save = dialog.getByRole("button", { name: "保存评价" });
      await save.click();
      if (mode === "revokeOnSave") {
        await expect(dialog).toHaveCount(0);
        await expect(page.getByText(/当前来源没有可用索引/)).toBeVisible();
        await expect(page.getByText(/已保存，已按原筛选/)).toHaveCount(0);
        return;
      }
      if (mode === "failSave") {
        await expect(dialog.getByRole("alert")).toBeVisible();
        await expect(dialog.getByLabel("反馈原因")).toHaveValue("测试草稿");
        await save.click();
      }
    }
    await expect(dialog).toHaveCount(0);
    await expect(page.getByText(/已保存，已按原筛选/)).toBeVisible();
    await expect(page.getByLabel("规则检查", { exact: true })).toContainText(
      "通过",
    );
    await expect(page.getByLabel("Agent 来源")).toContainText("Claude Code");
    await expect(
      page.getByRole("row").filter({ hasText: "检查说明书" }),
    ).toBeVisible();
    await expect(page.getByRole("button", { name: "下一页" })).toHaveCount(
      mode === "case" ? 1 : 0,
    );
    expect(await page.evaluate(() => window.staleSkillReads ?? 0)).toBe(0);
  });
}

test("Skill 两个版本没有同条件样本时禁止生成对照", async ({ page }) => {
  await page.goto(skillPage("unpaired"));
  await page.getByRole("row").filter({ hasText: "check-docs" }).press("Enter");
  await page.getByRole("row").filter({ hasText: "检查说明书" }).press("Enter");
  const dialog = page.getByRole("dialog", { name: "check-docs" });
  await dialog.getByRole("button", { name: "加入基准" }).click();
  await dialog.getByLabel("测试任务").fill("不同的任务");
  await dialog.getByLabel("输入与环境").fill("默认");
  await dialog.getByLabel("手动标注版本").fill("v2");
  await dialog.getByRole("button", { name: "保存样本" }).click();
  await expect(dialog.getByText("编辑基准样本")).toBeVisible();
  await page.keyboard.press("Escape");
  await page.getByRole("button", { name: "评测与对照", exact: true }).click();
  await page.getByLabel("搜索基线版本", { exact: true }).click();
  await page.getByRole("option", { name: /v1/ }).click();
  await page.getByLabel("搜索候选版本", { exact: true }).click();
  await page.getByRole("option", { name: /v2/ }).click();
  await page.getByRole("checkbox", { name: /选择 文档 v1/ }).click();
  await page.getByRole("checkbox", { name: /选择 不同的任务 v2/ }).click();
  await expect(page.getByText(/没有匹配组/)).toBeVisible();
  await expect(
    page.getByRole("button", { name: "生成对照报告" }),
  ).toBeDisabled();
});

test("Skill 矩阵按来源下钻，展示写入证据并在撤权后关闭详情", async ({
  page,
}) => {
  await page.goto(fixture + "&skills" + board.replace("/board", "/usage"));
  await expect(page.getByText("OpenCode · 已关闭")).toBeVisible();
  await page
    .getByRole("button", { name: /查看 Claude Code 的 check-docs/ })
    .click();
  const row = page.getByRole("row").filter({ hasText: "检查说明书" });
  await row.press("Enter");
  const dialog = page.getByRole("dialog", { name: "check-docs" });
  await expect(dialog.getByText("/fixture/manual.md")).toBeVisible();
  await expect(dialog.getByText("多次调用共享")).toBeVisible();
  await expect(dialog.getByRole("link", { name: "定位写入" })).toHaveAttribute(
    "href",
    /tool-write/,
  );
  await expect(dialog.getByRole("link", { name: "定位调用" })).toHaveAttribute(
    "href",
    /tool-invoke/,
  );
  await page.evaluate(() => window.revokeFixtureSource());
  await expect(dialog).toHaveCount(0);
  await expect(page.getByText(/当前来源没有可用索引/)).toBeVisible();
  await expect(page.getByText("check-docs")).toHaveCount(0);
});

test("Skill 使用反馈独立保存，回复与文件可回溯，保留大整数 Token", async ({
  page,
}) => {
  await page.goto(
    fixture + "&skills&insights" + board.replace("/board", "/usage"),
  );
  await page.getByText("执行、Token 与反馈明细").click();
  await expect(
    page
      .getByLabel("Token 与使用反馈")
      .getByText("9,007,199,254,740,993", { exact: true }),
  ).toBeVisible();
  await page
    .getByRole("button", { name: /查看 Claude Code 的 check-docs/ })
    .click();
  await page.getByRole("row").filter({ hasText: "检查说明书" }).press("Enter");
  const dialog = page.getByRole("dialog", { name: "check-docs" });
  await expect(dialog.getByText("check-docs、write")).toBeVisible();
  await expect(dialog.getByRole("link", { name: "定位回复" })).toHaveAttribute(
    "href",
    /anchor=reply-anchor$/,
  );
  await dialog.getByRole("button", { name: "添加回复反馈" }).click();
  await dialog.getByLabel("采纳情况", { exact: true }).click();
  await page.getByRole("option", { name: "直接采纳" }).click();
  await dialog.getByLabel("反馈原因").fill("确认可交付");
  await dialog.getByRole("button", { name: "保存评价" }).click();
  await expect(dialog.getByText("直接采纳 · 确认可交付")).toBeVisible();
  await expect(
    dialog.getByRole("button", { name: "添加本次 Skill 贡献反馈" }),
  ).toBeVisible();
  await expect(
    dialog.getByRole("button", { name: "添加文件反馈" }),
  ).toBeVisible();
  await dialog.getByRole("button", { name: "修改回复反馈" }).click();
  await dialog.getByRole("button", { name: "清除评价" }).click();
  await expect(
    dialog.getByRole("button", { name: "添加回复反馈" }),
  ).toBeVisible();
  await page.evaluate(() => window.revokeFixtureSource());
  await expect(dialog).toHaveCount(0);
});
test("Skill 搜索的迟到结果不覆盖撤权后的空状态", async ({ page }) => {
  await page.goto(fixture + "&skills" + board.replace("/board", "/usage"));
  await expect(page.getByText("check-docs")).toBeVisible();
  const input = page.getByLabel("搜索 Skill");
  await input.fill("delayed");
  await input.press("Enter");
  await expect
    .poll(() => page.evaluate(() => window.platformReads.usage))
    .toBeGreaterThan(1);
  await page.evaluate(() => window.revokeFixtureSource());
  await expect(page.getByText(/当前来源没有可用索引/)).toBeVisible();
  await page.waitForTimeout(700);
  await expect(page.getByText("check-docs")).toHaveCount(0);
  await expect(input).toHaveValue("");
});

test("保存草稿保留其他标签移动，同字段冲突保留草稿", async ({ page }) => {
  await page.goto(fixture + board);
  await page
    .locator('[data-slot="card"]')
    .filter({ has: page.getByText("跨页卡片", { exact: true }) })
    .getByRole("button", { name: "编辑" })
    .click();
  const dialog = page.getByRole("dialog", { name: "编辑记录" });
  await dialog.getByLabel("标题").fill("草稿改名");
  await page.evaluate(() => window.platformPatchCard({ state: "完成" }));
  await dialog.getByRole("button", { name: "保存" }).click();
  await expect(dialog).toHaveCount(0);
  const completed = page.getByRole("region", { name: "完成", exact: true });
  await expect(completed.getByText("草稿改名")).toBeVisible();
  await completed.getByRole("button", { name: "编辑" }).click();
  await dialog.getByLabel("标题").fill("第二个草稿");
  await page.evaluate(() => window.platformPatchCard({ title: "别处改名" }));
  await dialog.getByRole("button", { name: "保存" }).click();
  await expect(dialog.getByRole("alert")).toHaveText(/字段已在别处更新/);
  await expect(dialog.getByLabel("标题")).toHaveValue("第二个草稿");
});

test("插件入口归入现有分组并可搜索，工具栏保持紧凑", async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 860 });
  await page.goto(fixture + "#/requests?range=all");
  await expect(
    page.getByRole("navigation", { name: "扩展", exact: true }),
  ).toHaveCount(0);
  const observation = page.getByRole("navigation", {
    name: "观测",
    exact: true,
  });
  await expect(
    observation.getByRole("link", { name: "测试任务看板" }),
  ).toBeVisible();
  await expect(
    page
      .getByRole("navigation", { name: "供给与连接" })
      .getByRole("link", { name: "测试归档" }),
  ).toBeVisible();
  await expect(page.getByRole("link", { name: "查看归档" })).toBeVisible();
  const toolbar = (await page.locator("[data-request-toolbar]").boundingBox())!;
  expect(toolbar.y + toolbar.height).toBeLessThanOrEqual(172);
  await observation
    .getByRole("link", { name: "会话与任务流", exact: true })
    .click();
  await expect(page.getByRole("link", { name: "查看归档" })).toBeVisible();
  const sessions = (await page
    .locator("[data-session-toolbar]")
    .boundingBox())!;
  expect(sessions.y + sessions.height).toBeLessThanOrEqual(172);
  await page.keyboard.press("Meta+k");
  await page.getByPlaceholder("搜索页面或插件入口…").fill("测试任务看板");
  await page.keyboard.press("Enter");
  await expect(page).toHaveURL(new RegExp(board + "$"));
  const directoryCard = page.getByText("目录来源卡片", { exact: true });
  await expect(directoryCard).toBeVisible();
  await expect(
    page.getByText("fixture-cursor-model", { exact: true }),
  ).toBeVisible();
  await expect(
    page
      .getByRole("link", { name: "打开关联会话" })
      .and(page.locator('a[data-workspace-title="目录会话"]')),
  ).toHaveAttribute(
    "href",
    "#/sessions/org.example.reader%3Aimported?scope=unified&source=org.example.reader%3Asource",
  );
});

test("会话、项目和全宽看板同步，保护草稿并停止后台轮询", async ({ page }) => {
  test.setTimeout(45000);
  await page.goto(fixture + board);
  await expect(page.getByText("跨页卡片", { exact: true })).toBeVisible();
  await page
    .getByRole("link", { name: "打开关联会话" })
    .and(page.locator('a[data-workspace-title="修复登录"]'))
    .click();
  const inspector = page.getByRole("complementary", { name: "会话检视栏" });
  await expect(inspector.getByText("生成中")).toBeVisible();
  await inspector.getByLabel("移动 跨页卡片").click();
  await page.getByRole("option", { name: "进行中" }).click();
  await expect(inspector.getByLabel("移动 跨页卡片")).toHaveText(/进行中/);
  const sessionHash = new URL(page.url()).hash;
  await page.evaluate(() => {
    location.hash = "#/projects/fixture-project";
  });
  await expect(page.getByRole("tab", { name: "项目看板" })).toBeVisible();
  await expect(
    page
      .getByRole("region", { name: "进行中", exact: true })
      .getByText("跨页卡片"),
  ).toBeVisible();
  await page.getByRole("combobox", { name: "移动 跨页卡片" }).click();
  await page.getByRole("option", { name: "完成" }).click();
  await expect(
    page
      .getByRole("region", { name: "完成", exact: true })
      .getByText("跨页卡片"),
  ).toBeVisible();
  await page.evaluate((route) => {
    location.hash = route;
  }, archive);
  await expect(page.getByRole("heading", { name: "测试归档" })).toBeVisible();
  await page.keyboard.press("Meta+1");
  const background = ["board", "session-slot", "project-slot", "archive"];
  const counts = () =>
    page.evaluate(
      (keys) => keys.map((key) => window.platformReads[key]),
      background,
    );
  const before = await counts();
  expect(before.every((value) => typeof value === "number" && value > 0)).toBe(
    true,
  );
  await page.waitForTimeout(12000);
  expect(await counts()).toEqual(before);
  await page.getByRole("link", { name: "测试任务看板" }).click();
  await expect(
    page
      .getByRole("region", { name: "完成", exact: true })
      .getByText("跨页卡片"),
  ).toBeVisible();
  await page.getByRole("button", { name: "新建记录", exact: true }).click();
  await page.getByLabel("标题").fill("未保存草稿");
  await page.keyboard.press("Meta+1");
  const guard = page.getByRole("dialog", { name: "当前页面含有未保存修改" });
  await expect(guard).toBeVisible();
  await guard.getByRole("button", { name: "放弃未保存修改" }).click();
  await page.evaluate((hash) => {
    location.hash = hash;
  }, sessionHash);
  await expect(inspector.getByLabel("移动 跨页卡片")).toHaveText(/完成/);
  await page.keyboard.press("Meta+1");
  await page.getByRole("link", { name: "测试任务看板" }).click();
  await expect(page).toHaveURL(new RegExp(board + "$"));
  await expect(
    page.getByRole("heading", { name: "测试任务看板" }),
  ).toBeVisible();
  await page.keyboard.press("Meta+1");
  await page.evaluate(() => {
    location.hash = "#/plugins";
  });
  const toggle = page.getByRole("switch", { name: "启用 测试插件" });
  await expect(page.getByRole("link", { name: "测试任务看板" })).toBeVisible();
  await expect(toggle).toBeChecked();
  await toggle.click();
  await page
    .getByRole("dialog", { name: "确认停用「测试插件」" })
    .getByRole("button", { name: "确认操作" })
    .click();
  await expect(toggle).not.toBeChecked();
  await page.keyboard.press("Meta+1");
  await expect(page.getByRole("link", { name: "测试任务看板" })).toHaveCount(0);
  await page.evaluate((hash) => {
    location.hash = hash;
  }, sessionHash);
  await expect(inspector).toBeVisible();
  await expect(inspector.getByText("跨页卡片", { exact: true })).toHaveCount(0);
  await page.getByRole("link", { name: /^插件中心/ }).click();
  await expect(toggle).not.toBeChecked();
  await toggle.click();
  await page
    .getByRole("dialog", { name: "确认启用「测试插件」" })
    .getByRole("button", { name: "确认操作" })
    .click();
  await expect(toggle).toBeChecked();
  await page.keyboard.press("Meta+1");
  await page.getByRole("link", { name: "测试任务看板" }).click();
  await expect(
    page
      .getByRole("region", { name: "完成", exact: true })
      .getByText("跨页卡片"),
  ).toBeVisible();
});

test("项目收起后仍可看清改动类型、最近文件和会话，单一路径保留目录名", async ({
  page,
}) => {
  await page.goto(
    fixture + "&consumers&catalog" + board.replace("/board", "/outputs"),
  );
  const project = page.getByRole("button", { name: "atlas", exact: true });
  const summary = page.getByRole("row").filter({ has: project });
  const tests = page.getByRole("button", { name: "repeat/tests", exact: true });
  await expect(tests).toBeVisible();
  await expect(page.getByText("login.spec.ts", { exact: true })).toBeVisible();
  await tests.click();
  await expect(page.getByText("login.spec.ts", { exact: true })).toHaveCount(0);
  await project.click();
  await expect(tests).toHaveCount(0);
  await expect(summary).toContainText("代码 3 · 文档 1");
  await expect(summary).toContainText("最近编辑 src/login.ts");
  await expect(summary).toContainText("最近会话 · 补充登录测试");
  await page.getByLabel("搜索交付物").fill("login");
  await page.getByLabel("搜索交付物").press("Enter");
  await expect(summary).toContainText("代码 1");
  await expect(summary).not.toContainText("文档 1");
});

test("按成果展示工程与办公套件，保留目录、历史和查询前的折叠状态", async ({
  page,
}) => {
  await page.goto(
    fixture + "&consumers&catalog" + board.replace("/board", "/outputs"),
  );
  await expect(
    page.getByRole("checkbox", { name: "仅看本机存在" }),
  ).toBeDisabled();
  const button = (name: string) =>
    page.getByRole("button", { name, exact: true });
  await expect(page.getByText("README.md", { exact: true })).toHaveCount(1);
  await button("/demo/login.ts").click();
  await expect(page.getByRole("link", { name: "补充测试" })).toHaveAttribute(
    "href",
    "#/sessions/s1",
  );
  await button("加载更多 · src").click();
  await expect(button("/demo/later.ts")).toBeVisible();
  await expect(button("atlas")).toHaveCount(1);
  await button("src").press("Enter");
  await expect(button("/demo/login.ts")).toHaveCount(0);
  await page.getByLabel("搜索交付物").fill("login");
  await page.getByLabel("搜索交付物").press("Enter");
  await expect(button("/demo/login.ts")).toBeVisible();
  await button("清除").click();
  await expect(button("src")).toHaveAttribute("aria-expanded", "false");
  await button("市场调研").click();
  await expect(button("/demo/竞品汇报.pptx")).toBeVisible();
  await page.getByRole("tab", { name: "按目录" }).click();
  await expect(button("研究资料")).toBeVisible();
  await page.getByRole("tab", { name: "按文件" }).click();
  await expect(button("atlas")).toHaveCount(0);
  await page.getByRole("combobox", { name: "交付物类型" }).click();
  await page.getByRole("option", { name: "演示文稿" }).click();
  await expect(button("/demo/竞品汇报.pptx")).toBeVisible();
  await expect(button("/demo/调研报告.docx")).toHaveCount(0);
});

test("按目录逐层浏览并用面包屑返回，按文件保留独立路径", async ({ page }) => {
  await page.goto(
    fixture + "&consumers&catalog" + board.replace("/board", "/outputs"),
  );
  const button = (name: string) =>
    page.getByRole("button", { name, exact: true });
  await page.getByRole("tab", { name: "按目录" }).click();
  await button("atlas").click();
  await button("repeat").click();
  await button("tests").click();
  await expect(button("/demo/login.spec.ts")).toBeVisible();
  await button("返回上级目录").click();
  await expect(button("tests")).toBeVisible();
  await page
    .getByRole("navigation", { name: "文件路径" })
    .getByRole("button", { name: "atlas" })
    .click();
  await button("src").click();
  await button("加载更多 · src").click();
  await expect(button("/demo/later.ts")).toBeVisible();
  await button("全部目录").click();
  await expect(button("研究资料")).toBeVisible();
  await page.getByRole("tab", { name: "按文件" }).click();
  await expect(button("/demo/README.md")).toBeVisible();
});

test("过程记录可查、可标记为交付并撤销，写入数保持不变", async ({ page }) => {
  await page.goto(
    fixture +
      "&consumers&catalog&classified" +
      board.replace("/board", "/outputs"),
  );
  const button = (name: string) =>
    page.getByRole("button", { name, exact: true });
  const report = button("/demo/验收报告.xlsx");
  await expect(button("交付与项目 0")).toHaveAttribute("aria-pressed", "true");
  await expect(report).toHaveCount(0);
  await button("过程文件 1").click();
  await report.press("Enter");
  await expect(page.getByText("测试运行产生的报告或追踪文件")).toBeVisible();
  await button("标记为交付").click();
  await expect(button("过程文件 0")).toBeVisible();
  await button("交付文件 1").click();
  await expect(page.getByText(/2 次确认写入/)).toBeVisible();
  if ((await report.getAttribute("aria-expanded")) !== "true")
    await report.click();
  await button("恢复自动归类").click();
  await expect(button("过程文件 1")).toBeVisible();
  await page.getByLabel("搜索交付物").fill("验收报告");
  await page.getByLabel("搜索交付物").press("Enter");
  await expect(button("全部文件 1")).toHaveAttribute("aria-pressed", "true");
  await expect(page.getByText(/匹配 1 个过程文件/)).toBeVisible();
  await expect(report).toBeVisible();
  await page.getByRole("tab", { name: "按文件" }).click();
  await report.click();
  await button("标记为交付").click();
  await expect(page.getByText(/匹配 1 份交付文件/)).toBeVisible();
  await expect(page.getByLabel("搜索交付物")).toHaveValue("验收报告");
  await expect(page.getByRole("tab", { name: "按文件" })).toHaveAttribute(
    "aria-selected",
    "true",
  );
});

test("版本名只作提示，明确选择后续文件才转入历史且可撤销", async ({ page }) => {
  await page.goto(
    fixture +
      "&consumers&catalog&classified&versions" +
      board.replace("/board", "/outputs"),
  );
  const button = (name: string) =>
    page.getByRole("button", { name, exact: true });
  await expect(button("交付文件 2")).toBeVisible();
  const old = button("/demo/报价单-v1.xlsx");
  await old.click();
  await expect(page.getByText(/文件名含版本标记/)).toBeVisible();
  await expect(button("将本文件归入旧版")).toBeDisabled();
  await button("选择后续版本").click();
  await page.getByRole("option", { name: "报价单-v2.xlsx" }).click();
  await button("将本文件归入旧版").click();
  await expect(button("交付文件 1")).toBeVisible();
  await expect(old).toHaveCount(0);
  await button("历史记录 1").click();
  if ((await old.getAttribute("aria-expanded")) !== "true") await old.click();
  await expect(page.getByText(/已确认后续版本/)).toBeVisible();
  await button("恢复自动归类").click();
  await expect(button("交付文件 2")).toBeVisible();
});

test("Git 文件视图合并重复路径，工作区差异和对应提交可分别查看", async ({
  page,
}) => {
  await page.goto(
    fixture + "&consumers&catalog&git" + board.replace("/board", "/outputs"),
  );
  const button = (name: string) =>
    page.getByRole("button", { name, exact: true });
  await button("查询关联 PR").click();
  await page.getByRole("tab", { name: /^文件/ }).click();
  const login = page.getByRole("row").filter({ has: button("/demo/login.ts") });
  await expect(login).toHaveCount(1);
  await expect(login).toContainText("已修改");
  await login.getByRole("button", { name: "查看差异" }).click();
  await expect(page.getByRole("dialog")).toContainText("+working");
  await page.keyboard.press("Escape");
  await login.getByRole("button", { name: "修复登录校验" }).click();
  await expect(button("PR #42 修复登录流程")).toHaveAttribute(
    "aria-expanded",
    "true",
  );
  await expect(button("修复登录校验")).toHaveAttribute("aria-expanded", "true");
  await expect(button("修复登录校验")).toBeFocused();
  await expect(button("复制完整 SHA")).toHaveCount(3);
});

for (const lab of [false, true]) {
  const name = lab ? "MR" : "PR";
  test(`Git 提交按需归入 ${name}，保留独立提交和同路径工作区差异`, async ({
    page,
  }) => {
    await page.goto(
      fixture +
        "&consumers&catalog&git" +
        (lab ? "&lab" : "") +
        board.replace("/board", "/outputs"),
    );
    const button = (name: string) =>
      page.getByRole("button", { name, exact: true });
    const title = lab ? "MR !42 修复登录流程" : "PR #42 修复登录流程";
    await expect(button("修复登录校验")).toHaveCount(1);
    await expect(button(title)).toHaveCount(0);
    await button("查询关联 " + name).click();
    await expect(button(title)).toBeVisible();
    await expect(button("修复登录校验")).toHaveCount(0);
    await expect(button("补充登录测试")).toHaveCount(0);
    await expect(button("更新独立文档")).toHaveCount(1);
    await expect(page.getByText("已合并 · 2 条提交")).toBeVisible();
    await button(title).press("Enter");
    await expect(page.getByText("检查登录失败时的提示。")).toBeVisible();
    await expect(page.getByRole("link", { name: /查看详情/ })).toHaveAttribute(
      "href",
      lab
        ? "https://gitlab.com/team/atlas/-/merge_requests/42"
        : "https://github.com/team/atlas/pull/42",
    );
    await expect(button("修复登录校验")).toHaveCount(1);
    await button("修复登录校验").click();
    await button("查看差异").click();
    await expect(page.getByRole("dialog")).toContainText("+validation");
    await page.getByRole("tab", { name: "并排" }).click();
    const patch = page.getByRole("dialog").getByRole("table");
    await expect(
      patch.getByRole("row").filter({ hasText: "+validation" }),
    ).toContainText("-before");
    await expect(
      patch.getByRole("row").filter({ hasText: "+new" }).locator("td"),
    ).toHaveText(["10", "-old", "11", "+new"]);
    await page.getByRole("tab", { name: "统一" }).click();
    await expect(
      patch.getByRole("row").filter({ hasText: " common" }).locator("td"),
    ).toHaveText(["4", "5", " common"]);
    await page.keyboard.press("Escape");
    await button(title).click();
    await button("未提交变更").click();
    await button("查看差异").click();
    await expect(page.getByRole("dialog")).toContainText("+working");
    await page.evaluate(() => window.revokeFixtureSource());
    await expect(page.getByRole("dialog")).toHaveCount(0);
    await expect(page.getByText("未取得项目目录许可")).toBeVisible();
    await expect(button(title)).toHaveCount(0);
  });
}

test("目录续页期间撤权，旧目录和在途文件不再可见", async ({ page }) => {
  await page.goto(
    fixture + "&consumers&catalog" + board.replace("/board", "/outputs"),
  );
  await page.getByRole("button", { name: "加载更多 · src" }).click();
  await page.evaluate(() => window.revokeFixtureSource());
  await expect(page.getByText("未取得项目目录许可")).toBeVisible();
  await page.waitForTimeout(400);
  await expect(page.getByText(/login\.ts|later\.ts|市场调研/)).toHaveCount(0);
});

test("交付物按宿主游标翻页，撤权立即清空来源报告并丢弃在途响应", async ({
  page,
}) => {
  await page.goto(fixture + "&consumers" + board.replace("/board", "/outputs"));
  await expect(page.getByText("first.md", { exact: true })).toBeVisible();
  await expect(page.getByText("未取得项目目录许可")).toBeVisible();
  await expect(page.getByRole("link", { name: "CLI 会话" })).toHaveAttribute(
    "href",
    "#/sessions/cli%3A1?scope=unified&source=org.example%3Asource",
  );
  await page.getByRole("button", { name: "下一页", exact: true }).click();
  await expect(page.getByText("second.md", { exact: true })).toBeVisible();
  await expect(page.getByText("first.md", { exact: true })).toHaveCount(0);
  const count = await page.evaluate(() =>
    Object.values(window.platformReads).reduce((a, b) => a + b, 0),
  );
  await page.getByLabel("搜索交付物").fill("delayed");
  await page.getByLabel("搜索交付物").press("Enter");
  await expect
    .poll(() =>
      page.evaluate(() =>
        Object.values(window.platformReads).reduce((a, b) => a + b, 0),
      ),
    )
    .toBeGreaterThan(count);
  await page.evaluate(() => window.revokeFixtureSource());
  await expect(page.getByText("未取得项目目录许可")).toBeVisible();
  await page.waitForTimeout(750);
  await expect(page.getByText(/first\.md|second\.md|CLI 会话/)).toHaveCount(0);
});

test("笔记需重新选择目录时保留历史口径并阻止发送和生成", async ({ page }) => {
  await page.goto(fixture + "&consumers" + board.replace("/board", "/notes"));
  await expect(page.getByRole("button", { name: "立即整理" })).toBeDisabled();
  await expect(page.getByText(/历史活动记录 8 条（混合口径）/)).toBeVisible();
  await page.getByRole("button", { name: "插件设置" }).click();
  const dialog = page.getByRole("dialog", { name: "活动笔记设置" });
  const region = dialog.getByRole("region", { name: "笔记发送范围" });
  await expect(region).toContainText("fixture-cli");
  await expect(region).toContainText("在本机按时段筛选");
  await expect(region).toContainText("项目名、会话标题和事件类型");
  await expect(region).toContainText("标题可能取自第一条提问");
  await expect(region.getByRole("checkbox")).toHaveCount(2);
  await expect(region.getByRole("checkbox").first()).not.toBeChecked();
  await expect(region.getByRole("checkbox").last()).not.toBeChecked();
  await expect(
    dialog.getByRole("button", { name: "确认发送范围" }),
  ).toBeDisabled();
  await expect(
    dialog.getByRole("button", { name: "恢复 App 默认目录" }),
  ).toBeVisible();
  await expect(dialog).not.toContainText("/owned/default");
  await page.keyboard.press("Escape");
  await expect(dialog).toHaveCount(0);
});

test("确认之前的摘录范围后，明确失败显示原因并允许直接重试", async ({
  page,
}) => {
  await page.goto(
    fixture + "&consumers&retryJournal" + board.replace("/board", "/notes"),
  );
  const region = page.getByRole("region", { name: "笔记发送范围" });
  const run = page.getByRole("button", { name: "立即整理" });
  await expect(region).toHaveCount(0);
  await expect(run).toBeEnabled();
  await run.click();
  await expect(region).toBeVisible();
  await expect(region).toContainText("自动整理已暂停");
  expect(await page.evaluate(() => window.journalRun)).toBeUndefined();
  await expect(region.getByRole("checkbox").first()).toBeChecked();
  await expect(region.getByRole("checkbox").last()).not.toBeChecked();
  await page.getByRole("button", { name: "确认发送范围" }).click();
  await expect(region).toHaveCount(0);
  await expect(run).toBeEnabled();
  expect(await page.evaluate(() => window.journalRun)).toBeUndefined();
  await run.click();
  await expect(page.getByRole("alert")).toContainText("HTTP 429");
  expect(await page.evaluate(() => window.journalRun)).toMatchObject({
    kind: "run-journal",
  });
  await expect(region).toHaveCount(0);
  await expect(page.getByText(/已授权发送|撤销发送授权/)).toHaveCount(0);
  await expect(run).toBeEnabled();
  await run.click();
  await expect(
    page.getByRole("article", { name: "活动笔记内容" }),
  ).toContainText("重试成功的笔记");
  await expect(page.getByText("活动整理未完成")).toHaveCount(0);
});

test("笔记设置允许改选摘录与撤销，插件中心使用同一份发送授权", async ({
  page,
}) => {
  await page.goto(
    fixture + "&consumers&retryJournal" + board.replace("/board", "/notes"),
  );
  await page.getByRole("button", { name: "插件设置" }).click();
  const dialog = page.getByRole("dialog", { name: "活动笔记设置" });
  await dialog.getByRole("button", { name: "确认发送范围" }).click();
  await page.getByRole("button", { name: "插件设置" }).click();
  await expect(dialog).toContainText("已授权发送");
  await dialog.getByRole("checkbox").last().click();
  await dialog.getByRole("button", { name: "保存发送范围" }).click();
  await expect(dialog).toHaveCount(0);
  await page.evaluate(() => {
    location.hash = "#/plugins";
  });
  await page.getByRole("row").filter({ hasText: "测试插件" }).click();
  await page.getByRole("button", { name: "活动笔记设置" }).click();
  await expect(dialog.getByRole("checkbox").last()).toBeChecked();
  await dialog.getByRole("button", { name: "撤销发送授权" }).click();
  await expect(dialog).toHaveCount(0);
  await page.evaluate(
    (hash) => {
      location.hash = hash;
    },
    board.replace("/board", "/notes"),
  );
  await expect(page.getByText(/发送范围待确认/)).toBeVisible();
  await page.getByRole("button", { name: "立即整理" }).click();
  await expect(
    dialog.getByRole("button", { name: "确认发送范围" }),
  ).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(page.getByText(/发送范围待确认/)).toBeVisible();
});

test("活动笔记按 Markdown 排版，复制时保留原始标记", async ({ page }) => {
  await page.addInitScript(() => {
    let text = "";
    Object.defineProperty(navigator, "clipboard", {
      configurable: true,
      value: {
        writeText: async (value: string) => {
          text = value;
        },
        readText: async () => text,
      },
    });
  });
  await page.goto(fixture + "&consumers" + board.replace("/board", "/notes"));
  const tree = page.getByLabel("活动笔记时间树").getByRole("navigation");
  const article = page.getByRole("article", { name: "活动笔记内容" });
  await tree.getByRole("button", { name: /22:00/ }).click();
  await expect(
    article.getByRole("heading", { name: "相册 · 照片排序", level: 2 }),
  ).toBeVisible();
  await expect(article.locator("strong")).toHaveText("没有日期的放在最后");
  await expect(article.getByRole("listitem")).toHaveCount(2);
  await expect(article.locator("li code")).toHaveText("v2.1");
  await expect(article).toContainText("sort by date");
  await expect(article).not.toContainText("```text");
  await article
    .locator("header")
    .getByRole("button", { name: "复制", exact: true })
    .click();
  const copied = await page.evaluate(() => navigator.clipboard.readText());
  expect(copied).toContain("## 相册 · 照片排序\n\n");
  expect(copied).toContain("**没有日期的放在最后**");
  expect(copied).toContain("\n- 在 `v2.1`");
  expect(copied).toContain("```text\nsort by date\n```");
});

test("连点笔记只替换正文，晚到的旧正文不会覆盖当前笔记", async ({ page }) => {
  await page.goto(fixture + "&consumers" + board.replace("/board", "/notes"));
  const tree = page.getByLabel("活动笔记时间树").getByRole("navigation");
  const article = page.getByRole("article", { name: "活动笔记内容" });
  await expect(article).toContainText("保留的历史正文");
  const originalTree = await tree.elementHandle();
  const group = tree.getByRole("button", { name: /2026-12-12/ });
  await group.click();
  const settings = page.getByRole("button", { name: "插件设置" });
  await settings.click();
  const draft = page
    .getByRole("region", { name: "笔记发送范围" })
    .getByRole("checkbox")
    .first();
  await draft.click();
  await expect(draft).toBeChecked();
  await page.keyboard.press("Escape");
  await expect(draft).toHaveCount(0);
  const offset = await tree.evaluate((el) => {
    el.scrollTop = el.scrollHeight;
    return el.scrollTop;
  });
  expect(offset).toBeGreaterThan(0);
  await tree.getByRole("button", { name: /02:00/ }).click();
  await expect(article).toHaveAttribute("aria-busy", "true");
  await expect(article).not.toContainText("保留的历史正文");
  await expect(article.getByRole("button", { name: "复制" })).toBeDisabled();
  await expect(article.getByRole("button", { name: "删除" })).toBeDisabled();
  await expect
    .poll(() => page.evaluate(() => Boolean(window.finishJournalRead)))
    .toBe(true);
  const latest = tree.getByRole("button", { name: /01:00/ });
  await latest.click();
  await expect(article).toContainText("笔记正文 01:00");
  await page.evaluate(() => {
    window.finishJournalRead!();
    return new Promise<void>((resolve) =>
      requestAnimationFrame(() => requestAnimationFrame(() => resolve())),
    );
  });
  await expect(article).toContainText("笔记正文 01:00");
  await expect(latest).toHaveAttribute("aria-current", "page");
  await expect(article.getByRole("button", { name: "复制" })).toBeEnabled();
  await expect(group).toHaveAttribute("aria-expanded", "false");
  expect(
    await originalTree!.evaluate((el) => el.isConnected && el.scrollTop),
  ).toBe(offset);
  await settings.click();
  await expect(draft).not.toBeChecked();
});

test("更改整理频率后保留当前笔记和目录，撤权后清除选择", async ({ page }) => {
  await page.goto(fixture + "&consumers" + board.replace("/board", "/notes"));
  const tree = page.getByLabel("活动笔记时间树").getByRole("navigation");
  const originalTree = await tree.elementHandle();
  await tree.getByRole("button", { name: /2026-12-12/ }).click();
  await tree.getByRole("button", { name: /21:00/ }).click();
  const cadence = page.locator("#journal-cadence");
  for (const name of ["每天（日报）", "每周（周报）"]) {
    await cadence.click();
    await page.getByRole("option", { name }).click();
    await expect(cadence).toContainText(name);
    await expect(page.getByRole("listbox")).toHaveCount(0);
    await expect(page.getByText("笔记正文 21:00")).toBeVisible();
    await expect(
      tree.getByRole("button", { name: /2026-12-12/ }),
    ).toHaveAttribute("aria-expanded", "false");
    expect(await originalTree!.evaluate((el) => el.isConnected)).toBe(true);
  }
  await page.evaluate(() => window.revokeFixtureSource());
  await expect(page.getByText("保留的历史正文")).toBeVisible();
  expect(await originalTree!.evaluate((el) => el.isConnected)).toBe(false);
});
