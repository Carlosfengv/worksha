import { test, expect } from "@playwright/test";

test("列表轮询期间，长会话原文读取可以完成", async ({ page }) => {
  await page.clock.install();
  await page.goto("/tests/frontend/task-memory.html?progress&review&slow");
  await expect(page.locator("body")).toHaveAttribute("data-highlights", "1");
  await page.clock.fastForward(10100);
  await page.clock.fastForward(3000);
  await expect(page.getByLabel("接着做")).toContainText("下一步补跨日测试");
  await expect(page.locator("body")).toHaveAttribute("data-highlights", "1");
});

test("单次要求留在工作历史，没有明确待办时不推荐接手", async ({ page }) => {
  await page.goto("/tests/frontend/task-memory.html?review&reason=taskOnly");
  await expect(page.getByLabel("接着做")).toContainText("当前进度未知");
  await expect(page.getByRole("button", { name: "准备交接" })).toHaveCount(0);
  await page.getByRole("button", { name: "工作历史" }).click();
  await expect(page.locator("tbody tr").first()).toContainText("仅限原任务");
  await page.getByRole("button", { name: "查看来源" }).click();
  await expect(page.getByText(/这项要求仅限原任务/)).toBeVisible();
  await expect(page.getByRole("button", { name: "确认并记住" })).toHaveCount(0);
});

test("工具证据有原文，版本变化后禁止复制旧交接", async ({ page, context }) => {
  await context.grantPermissions(["clipboard-read", "clipboard-write"]);
  await page.goto(
    "/tests/frontend/task-memory.html?progress&review&changed&tools",
  );
  await page.getByRole("button", { name: "准备交接" }).click();
  await expect(page.getByRole("link", { name: "查看原文" })).toHaveAttribute(
    "href",
    "#/sessions/claude?anchor=check",
  );
  await page.getByRole("checkbox", { name: /cargo test/ }).click();
  await page.getByRole("button", { name: "复制给 OpenCode" }).click();
  await expect(page.getByLabel("交接预览")).toContainText("未复制");
});

test("项目约定展示多个字段，自动进展不冒充长期决定", async ({ page }) => {
  await page.goto("/tests/frontend/task-memory.html?status=applied&multi");
  const first = page.locator("tbody tr").first();
  await expect(first).toContainText("默认导出 CSV");
  await expect(first).toContainText("按上海时区结算");
  await page.goto("/tests/frontend/task-memory.html?review&progress");
  await page.getByRole("button", { name: "工作历史" }).click();
  await page.getByRole("button", { name: "任务进展 1" }).click();
  await expect(first).toContainText("下一步补跨日测试");
  await expect(first).toContainText("可手动交接");
  await expect(first).not.toContainText("待确认");
  await first.getByRole("button", { name: "查看来源" }).click();
  await expect(page.getByText(/只有明确续做/)).toBeVisible();
  await expect(page.getByText(/确认后会长期保留/)).toHaveCount(0);
});

test("交接只复制用户选中的指南，引用记录可追溯到收到记忆的会话", async ({
  page,
  context,
}) => {
  await context.grantPermissions(["clipboard-read", "clipboard-write"]);
  await page.goto("/tests/frontend/task-memory.html?review&progress&handoff");
  const button = (name: string) =>
    page.getByRole("button", { name, exact: true });
  await expect(page.getByText("仓库约定")).toHaveCount(0);
  await button("读取本地指南").click();
  await expect(page.getByLabel("仓库指南")).toContainText("AGENTS.md");
  await button("准备交接").click();
  const panel = page.getByLabel("交接预览");
  await expect(panel).toContainText("下一步补跨日测试");
  const copy = button("复制给 OpenCode");
  await copy.click();
  await expect(panel).toContainText("已复制");
  expect(
    await page.evaluate(() => navigator.clipboard.readText()),
  ).not.toContain("AGENTS.md");
  await panel.getByRole("checkbox").click();
  await button("Claude Code").click();
  await button("复制给 Claude Code").click();
  await expect(panel).toContainText("已复制");
  expect(await page.evaluate(() => navigator.clipboard.readText())).toContain(
    "AGENTS.md#L8",
  );
  await button("引用记录").click();
  await expect(page.getByLabel("实际引用")).toContainText("附带了之前的进展");
  await expect(page.getByRole("link", { name: "账单验收" })).toHaveAttribute(
    "href",
    "#/task-memory?from=opencode",
  );
});
test("概览优先显示当前约定，按页读取，待确认和历史仍能单独核对", async ({
  page,
}) => {
  await page.goto(
    "/tests/frontend/task-memory.html?status=conflict&partial&many",
  );
  const button = (name: string) =>
    page.getByRole("button", { name, exact: true });
  await expect(button("设置自动记忆")).toHaveAttribute(
    "aria-expanded",
    "false",
  );
  await expect(button("开启整理与跨 Agent 使用")).toHaveCount(0);
  const first = page.locator("tbody tr").first();
  await expect(first).toContainText("约定 note0");
  await expect(page.getByText(/改为 JSON/)).toHaveCount(0);
  await expect(page.getByText("过期约定")).toHaveCount(0);
  await expect(page.getByLabel("接着做")).toContainText("补充时区边界测试");
  await button("项目知识").click();
  await button("当前约定 11").click();
  await button("下一页").click();
  await expect(first).toContainText("约定 note10");
  await button("等你确认 1").click();
  await expect(first).toContainText("原格式 CSV");
  await expect(first).toContainText("改为 JSON");
  await expect(first).toContainText("确认前不会自动带入");
  await expect(first).toContainText("可只更新变更字段");
  await expect(page.getByText("过期约定")).toHaveCount(0);
  await button("工作历史").click();
  await button("任务进展 1").click();
  await expect(first).toContainText("补充时区边界测试");
  await button("历史 1").click();
  await expect(first).toContainText("过期约定");
  await button("项目知识").click();
  await button("当前约定 11").click();
  await expect(first).toContainText("约定 note0");
  await expect(page.getByText(/原格式 CSV/)).toHaveCount(0);
  await button("等你确认 1").click();
  await button("核对").click();
  await expect(page.getByLabel("核对新旧决定")).toContainText("原决定仍保留");
});

test("长期偏好按项目展示，历史内容说明退出使用的原因", async ({ page }) => {
  const button = (name: string) =>
    page.getByRole("button", { name, exact: true });
  await page.goto("/tests/frontend/task-memory.html?status=applied&habit&many");
  await button("项目知识").click();
  await button("长期偏好 1").click();
  await expect(page.getByText(/临时要求不会保存为偏好/)).toBeVisible();
  await expect(page.locator("tbody tr")).toHaveCount(1);
  await button("当前约定 11").click();
  await expect(page.locator("tbody tr").first()).toContainText("约定 note0");
  for (const [params, reason] of [
    ["status=applied&expired&reason=completed", "已完成"],
    ["status=applied&expired&reason=temporary", "仅当次有效"],
    ["status=applied&expired&reason=obsolete", "已失效"],
    ["status=withdrawn&reason=superseded", "已被替代"],
  ]) {
    await page.goto("/tests/frontend/task-memory.html?" + params);
    await button("工作历史").click();
    await button("历史 1").click();
    await expect(page.locator("tbody tr").first()).toContainText(reason);
    await button("查看来源").click();
    await expect(page.getByText(new RegExp(reason + "[，。]"))).toBeVisible();
  }
});

test("来源失效和批量读取错误时不展示新旧摘要", async ({ page }) => {
  for (const [flag, note] of [
    ["unverified", "来源无法核对"],
    ["failed", "版本已变化"],
  ]) {
    await page.goto("/tests/frontend/task-memory.html?status=conflict&" + flag);
    await page.getByRole("button", { name: "查看建议 1" }).click();
    await expect(page.getByText(new RegExp(note))).toBeVisible();
    await expect(page.getByText(/原格式 CSV|改为 JSON/)).toHaveCount(0);
  }
});

test("重排模型失败不影响手动整理，重试后自动显示进度和就绪状态", async ({
  page,
}) => {
  await page.goto("/tests/frontend/task-memory.html?modelFailure");
  await expect(page.getByText(/BGE 未就绪.*E5 语义检索仍可用/)).toBeVisible();
  await expect(
    page.getByRole("button", { name: "手动整理", exact: true }),
  ).toBeEnabled();
  const retry = page.getByRole("button", { name: "重试准备模型" });
  await retry.click();
  await expect(page.getByText(/正在下载 BGE · 10.0 \/ 573.6 MB/)).toBeVisible();
  await expect(retry).toHaveCount(0);
  await expect(page.getByText("本机语义检索已就绪")).toBeVisible();
});

test("会话带出项目和已绑定的 Agent，一次授权启用明确决定自动记忆", async ({
  page,
}) => {
  await page.goto("/tests/frontend/task-memory.html?from=claude");
  await expect(page.getByLabel("本次会话")).toContainText("初始需求");
  await page.getByRole("button", { name: "设置自动记忆" }).click();
  await expect(page.getByText(/参与整理.*Claude.*OpenCode/)).toBeVisible();
  await expect(page.getByText(/模型服务.*a.example.*b.example/)).toBeVisible();
  await page.getByRole("button", { name: "开启整理与跨 Agent 使用" }).click();
  await expect(
    page.getByRole("heading", { name: /已开启自动整理.*Claude.*OpenCode/ }),
  ).toBeVisible();
  await expect(
    page.getByText(/明确决定自动记住，其他建议等你核对/),
  ).toBeVisible();
  await expect(page.getByText(/暂无可核对的对话操作/)).toBeVisible();
  await page.getByRole("button", { name: "设为临时会话" }).click();
  await page.getByRole("button", { name: "确认设为临时" }).click();
  await expect(page.getByLabel("本次会话")).toContainText("临时会话 ·");
  await expect(page.getByLabel("项目记忆设置")).toHaveCount(0);
  await expect(page.getByLabel("记忆分类")).toHaveCount(0);
  await expect(
    page.getByRole("button", { name: "手动整理此会话" }),
  ).toBeDisabled();
  await expect(page.getByRole("link", { name: "返回原会话" })).toHaveAttribute(
    "href",
    "#/sessions/claude",
  );
});
test("不猜测同等匹配服务，只有整理权限时不允许注入", async ({ page }) => {
  await page.goto("/tests/frontend/task-memory.html?ambiguous");
  await page.getByRole("button", { name: "设置自动记忆" }).click();
  await expect(
    page.getByRole("button", { name: "展开选择已有服务" }),
  ).toBeVisible();
  await expect(
    page.getByRole("button", { name: "开启整理与跨 Agent 使用" }),
  ).toHaveCount(0);
  await page.goto("/tests/frontend/task-memory.html?offline");
  await page.getByRole("button", { name: "设置自动记忆" }).click();
  await expect(page.getByText(/暂无可用模型服务/)).toBeVisible();
  await expect(page.getByRole("button", { name: "手动整理" })).toBeEnabled();
  await page.goto("/tests/frontend/task-memory.html?only");
  await page.getByRole("button", { name: "设置自动记忆" }).click();
  await page.getByRole("button", { name: "仅自动整理" }).click();
  await expect(page.getByText(/仅自动整理 · 不会自动带入对话/)).toBeVisible();
});
test("重启后明确确认才恢复，不加入新 Agent 或增加对话权限", async ({
  page,
}) => {
  const panel = page.getByLabel("项目记忆设置");
  for (const flag of ["standby&only", "deferred&ambiguous"]) {
    await page.goto("/tests/frontend/task-memory.html?restart&" + flag);
    await expect(panel).toContainText("已暂停");
    await expect(panel).toContainText("参与整理 · Claude");
    await expect(panel).not.toContainText("OpenCode");
    await expect(panel).not.toContainText("允许在对话中");
    await expect(page.getByText(/重排需要 macOS/)).toHaveCount(0);
    await panel.getByRole("button", { name: "确认按原设置恢复" }).click();
    await expect(panel).toContainText(
      flag.includes("only")
        ? "仅自动整理 · 不会自动带入对话"
        : "匹配时可带入 Claude",
    );
    await expect(panel).not.toContainText("OpenCode");
  }
});

test("原服务版本、来源或历史授权需重新核对时不显示快捷恢复", async ({
  page,
}) => {
  const panel = page.getByLabel("项目记忆设置");
  for (const flag of ["newVersion", "history", "missing", "offline"]) {
    await page.goto("/tests/frontend/task-memory.html?restart&" + flag);
    await expect(panel).toContainText("请重新核对");
    await expect(
      panel.getByRole("button", { name: "确认按原设置恢复" }),
    ).toHaveCount(0);
    await panel.getByRole("button", { name: "调整授权" }).click();
    await expect(panel).toContainText(
      flag === "offline" ? "暂无可用模型服务" : "允许参与的 Agent",
    );
    await expect(panel).not.toContainText("开启整理与跨 Agent 使用");
  }
});

test("从待确认建议到使用记录，回看原文并更正或忘记", async ({ page }) => {
  await page.goto("/tests/frontend/task-memory.html?from=claude&review");
  const click = (name: string) =>
    page.getByRole("button", { name, exact: true }).click();
  await click("查看建议 1");
  await click("核对");
  await expect(page.locator('a[href*="opencode?anchor=ev2"]')).toBeVisible();
  await click("确认并记住");
  await expect(page.getByText(/已确认并记住/)).toBeVisible();
  await click("全部记忆");
  await expect(page.getByLabel("本次会话")).toContainText("改为 JSON");
  await click("这条记忆错了");
  await click("更正与补充");
  await page.getByLabel("核对记忆内容").fill("改为 XLSX");
  await click("确认保存");
  await expect(page.getByLabel("交接预览")).toHaveText("改为 XLSX");
  await click("全部记忆");
  await expect(page.getByLabel("本次会话")).not.toContainText("改为 JSON");
  await click("查看来源");
  await click("忘记此任务");
  await click("确认忘记");
  await expect(page.getByText(/此分类暂无记忆/)).toBeVisible();
});

test("自动整理和注入分别授权，可在项目上暂停", async ({ page }) => {
  await page.goto("/tests/frontend/task-memory.html");
  const button = (name: string) =>
    page.getByRole("button", { name, exact: true });

  async function choose(name: string, label: string) {
    await button("展开" + name).click();
    await page.getByRole("option", { name: new RegExp(label) }).click();
  }
  await choose("记忆项目", "Demo");
  await button("设置自动记忆").click();
  await button("高级设置").click();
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
  await expect(page.getByText(/只带入已确认的约定/)).toBeVisible();
  await button("暂停").click();
  await expect(page.getByText(/已暂停该项目/)).toBeVisible();
  await expect(
    page.getByRole("heading", { name: /已暂停.*重新授权/ }),
  ).toBeVisible();
  await expect(button("暂停")).toHaveCount(0);
});

test("从会话补选其他 Agent，核对内容后仅保存选中的新决定", async ({ page }) => {
  await page.goto("/tests/frontend/task-memory.html?from=claude");
  const button = (name: string) =>
    page.getByRole("button", { name, exact: true });
  await button("手动整理此会话").click();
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
  await page.getByText("只读 MCP 交接", { exact: true }).click();
  await button("授权并导出连接").click();
  await expect(button("授权并导出连接")).toBeEnabled();
  await expect(page.getByText(/连接文件已保存/)).toHaveCount(0);
  await button("忘记此任务").click();
  await button("取消").click();
  await expect(preview).toBeVisible();
  await button("忘记此任务").click();
  await button("确认忘记").click();
  await expect(button("手动整理此会话")).toBeVisible();
});

test("自动记住的决定可撤销和重新记住，未确认的建议不会冒充已采纳", async ({
  page,
}) => {
  const button = (name: string) =>
    page.getByRole("button", { name, exact: true });
  await page.goto("/tests/frontend/task-memory.html?status=applied");
  await expect(page.getByText(/条 · 已自动记住/)).toBeVisible();
  await button("查看来源").click();
  await expect(button("确认并记住")).toHaveCount(0);
  await button("撤销记忆").click();
  await expect(
    page.getByText(/不会自动带入，也不会从这段原文再次整理/),
  ).toBeVisible();
  await button("重新记住").click();
  await expect(page.getByText(/已确认并记住/)).toBeVisible();
  await page.goto("/tests/frontend/task-memory.html?status=uncertain");
  await button("查看建议 1").click();
  await button("核对").click();
  await expect(page.getByText(/确认前不会自动带入/)).toBeVisible();
});
test("新旧决定对比，保留原决定或明确替换已看到的版本", async ({ page }) => {
  const button = (name: string) =>
    page.getByRole("button", { name, exact: true });
  const open = async () => {
    await page.goto("/tests/frontend/task-memory.html?status=conflict");
    await button("查看建议 1").click();
    await button("核对").click();
    const comparison = page.getByLabel("核对新旧决定");
    await expect(comparison).toContainText("原决定 · 账单导出 · 修订 3");
    await expect(comparison).toContainText("原格式 CSV");
    await expect(comparison).toContainText("新建议 · 账单导出");
    await expect(comparison).toContainText("改为 JSON");
  };
  await open();
  await button("保留原决定").click();
  await expect(page.getByText(/已保留原决定/)).toBeVisible();
  await open();
  await button("替换原决定").click();
  await expect(page.getByText(/已改用新决定/)).toBeVisible();
  await open();
  await button("更正与补充").click();
  await expect(page.getByText(/保存后会撤销/)).toBeVisible();
  await button("保存并替换原决定").click();
  await expect(page.getByText(/已保存到本机/)).toBeVisible();
});

test("部分更新先预览保留字段，沿用原文，格式偏好不会替用户改值", async ({
  page,
}) => {
  const button = (name: string) =>
    page.getByRole("button", { name, exact: true });
  await page.goto(
    "/tests/frontend/task-memory.html?status=conflict&partial&preference",
  );
  await button("查看建议 1").click();
  await button("核对").click();
  await expect(page.getByText(/2 项任务的格式更正为 XLSX/)).toBeVisible();
  await expect(page.getByText(/将保留「批次代号为 TM-17」/)).toBeVisible();
  await expect(button("整条替换")).toBeVisible();
  await button("只更新变更字段").click();
  await expect(page.getByText(/已更新变更字段/)).toBeVisible();
  const preview = page.getByLabel("交接预览");
  await expect(preview).toContainText("改为 JSON");
  await expect(preview).toContainText("批次代号为 TM-17");
  await expect(preview).not.toContainText(/CSV|XLSX/);
  await expect(page.getByRole("link", { name: /原文/ })).toHaveCount(2);
});
test("已过期内容保留原文，不可复制，也不显示为证据异常", async ({ page }) => {
  await page.goto("/tests/frontend/task-memory.html?status=applied&expired");
  await expect(page.getByText(/还没有可复用的约定/)).toBeVisible();
  await page.getByRole("button", { name: "工作历史" }).click();
  await page.getByRole("button", { name: "历史 1" }).click();
  await expect(page.getByText(/1 条 · 已过期/)).toBeVisible();
  await page.getByRole("button", { name: "查看来源", exact: true }).click();
  await expect(page.getByText(/全部内容已过期/)).toBeVisible();
  await expect(page.getByText(/有效至 2025-01-31/)).toBeVisible();
  await expect(
    page.getByRole("button", { name: "复制交接摘要" }),
  ).toBeDisabled();
  await expect(page.getByText(/部分证据已变化/)).toHaveCount(0);
  await expect(page.getByRole("link", { name: /原文/ })).toHaveCount(1);
});

test("对话管理随快捷授权开启，核对操作结果并在高级设置中单独关闭", async ({
  page,
}) => {
  await page.goto("/tests/frontend/task-memory.html?from=claude&receipt");
  const button = (name: string) =>
    page.getByRole("button", { name, exact: true });
  await button("设置自动记忆").click();
  await expect(page.getByText(/忘记会移除本地记忆/)).toBeVisible();
  await button("开启整理与跨 Agent 使用").click();
  await expect(page.getByText(/最近一次对话操作.*已记住/)).toBeVisible();
  await expect(page.getByText(/临时会话和未授权项目/)).toBeVisible();
  await page.getByText("在对话里管理记忆").click();
  await expect(page.getByText(/忘掉刚才的决定/)).toBeVisible();
  await button("高级设置").click();
  const control = page.getByRole("checkbox", { name: /允许在 Claude Code/ });
  await expect(control).toBeChecked();
  await control.click();
  await button("检查授权范围").click();
  await expect(page.getByRole("alert")).not.toContainText("移除唯一匹配");
  await button("确认授权并整理").click();
  await expect(page.getByText("在对话里管理记忆")).toHaveCount(0);
  await expect(page.getByText(/最近一次对话操作/)).toHaveCount(0);
  await expect(page.getByText(/明确决定自动记住/)).toBeVisible();
});

test("会话和项目记忆均可核对原文并补存，成功后不再提供重复入口", async ({
  page,
}) => {
  for (const view of ["conversation", "from=claude"]) {
    await page.goto("/tests/frontend/task-memory.html?missed&" + view);
    if (view === "conversation")
      await page.getByRole("button", { name: "记忆 · 待补存" }).click();
    await expect(page.getByText("松林返修登记统一采用 CSV 格式")).toBeVisible();
    await expect(page.getByRole("link", { name: "核对原文" })).toHaveAttribute(
      "href",
      "#/sessions/claude?anchor=ev0",
    );
    const retry = page.getByRole("button", { name: "一键补存" });
    await retry.click();
    await expect(
      page.getByText("已补存这条项目约定。", { exact: true }),
    ).toBeVisible();
    if (view === "conversation")
      await expect(
        page.getByRole("button", { name: "记忆 · 已补存" }),
      ).toBeVisible();
    await expect(retry).toHaveCount(0);
  }
});
test("本机自动重试时仍可核对原文并手动补存", async ({ page }) => {
  await page.goto(
    "/tests/frontend/task-memory.html?conversation&missed&retrying",
  );
  await page.getByRole("button", { name: "记忆 · 自动重试中" }).click();
  const pending = page.getByRole("region", { name: "待补存指令" });
  await expect(pending.getByText(/正在本机自动重试/)).toBeVisible();
  await expect(pending.getByRole("link", { name: "核对原文" })).toBeVisible();
  await pending.getByRole("button", { name: "一键补存" }).click();
  await expect(pending).toHaveCount(0);
  await expect(
    page.getByRole("button", { name: "记忆 · 已补存" }),
  ).toBeVisible();
});

test("多轮漏记能逐条补存，较早的指令不会被其他轮次覆盖", async ({ page }) => {
  const view = "/tests/frontend/task-memory.html?multiturn&offline";
  await page.goto(view);
  await expect(
    page.getByRole("navigation", { name: "待补存会话" }).getByRole("link"),
  ).toHaveAttribute("href", "#/task-memory?from=claude");
  for (const mode of ["conversation", "from=claude"]) {
    await page.goto(view + "&" + mode);
    if (mode === "conversation")
      await page.getByRole("button", { name: "记忆 · 待补存 2 条" }).click();
    const group = page.getByRole("region", { name: "待补存指令" });
    await expect(group.getByRole("button", { name: "一键补存" })).toHaveCount(
      2,
    );
    const older = group.getByRole("listitem").filter({ hasText: "月末归档" });
    await expect(older.getByRole("link")).toHaveAttribute(
      "href",
      "#/sessions/claude?anchor=ev1",
    );
    await older.getByRole("button").click();
    await expect(older).toHaveCount(0);
    await expect(group.getByText("海棠结算采用北京时间")).toBeVisible();
    await expect(group.getByRole("link")).toHaveAttribute(
      "href",
      "#/sessions/claude?anchor=ev2",
    );
    await group.getByRole("button").click();
    await expect(group).toHaveCount(0);
    await expect(
      page.getByText("已补存这条项目约定。", { exact: true }),
    ).toBeVisible();
  }
});
test("补存失败不显示成功，临时会话和已过期指令不提供补存", async ({ page }) => {
  const view = "/tests/frontend/task-memory.html?conversation&";
  const retry = page.getByRole("button", { name: "一键补存" });
  await page.goto(view + "missed&retryFailed");
  await page.getByRole("button", { name: "记忆 · 待补存" }).click();
  await retry.click();
  await expect(page.getByText(/未能确认补存结果/)).toBeVisible();
  await expect(page.getByText(/已(记住|补存)这条项目约定/)).toHaveCount(0);
  await page.goto(view + "missed&temporary");
  await page.getByRole("button", { name: "临时会话" }).click();
  await expect(retry).toHaveCount(0);
  await expect(page.getByText(/松林返修/)).toHaveCount(0);
  await page.goto(view + "denied");
  await page.getByRole("button", { name: "记忆 · 未处理" }).click();
  await expect(page.getByText(/已过期，没有记住/)).toBeVisible();
  await expect(retry).toHaveCount(0);
});

test("会话内区分自动决定和附带给模型的原文，直接撤销", async ({ page }) => {
  const button = (name: string) =>
    page.getByRole("button", { name, exact: true });
  await page.goto(
    "/tests/frontend/task-memory.html?conversation&status=applied",
  );
  await button("记忆 · 已自动记住").click();
  await expect(page.getByText(/本会话最近一次操作/)).toBeVisible();
  await expect(page.getByText("改为 JSON")).toBeVisible();
  await expect(page.getByRole("link", { name: "查看原文" })).toHaveAttribute(
    "href",
    "#/sessions/claude?anchor=ev1",
  );
  await button("撤销这条记忆").click();
  await expect(page.getByText(/已停止自动带入/)).toBeVisible();
  await expect(button("撤销这条记忆")).toHaveCount(0);
  await page.keyboard.press("Escape");
  await expect(button("记忆 · 已撤销")).toBeFocused();
  await page.goto(
    "/tests/frontend/task-memory.html?conversation&status=applied&attached",
  );
  await button("记忆 · 已附带").click();
  await expect(page.getByText(/不代表模型已采纳/)).toBeVisible();
  await expect(
    page.getByRole("link", { name: /OpenCode 原文/ }),
  ).toHaveAttribute("href", "#/sessions/opencode?anchor=ev2");
  await expect(
    page.getByRole("link", { name: "管理项目记忆" }),
  ).toHaveAttribute("href", "#/task-memory?from=claude");
  await page.getByText("更多操作").click();
  await button("撤销这条记忆").click();
  await expect(page.getByText(/撤销这条记忆，旧分享/)).toBeVisible();
  await expect(page.getByText("改为 JSON")).toHaveCount(0);
});

test("对话直接显示记忆摘要，解释本次及历史引用，原文一一对应", async ({
  page,
}) => {
  await page.setViewportSize({ width: 375, height: 675 });
  await page.goto(
    "/tests/frontend/task-memory.html?conversation&status=applied&attached&earlier",
  );
  const trigger = page.getByRole("button", { name: "记忆 · 已附带" });
  await expect(trigger).toContainText("账单导出 · 改为 JSON");
  await trigger.click();
  await expect(page.getByText(/为什么附带 · 问题点名了这项任务/)).toBeVisible();
  await page.getByText("更早附带的记忆 · 1").click();
  await expect(page.getByText(/你在继续这项任务/)).toBeVisible();
  await expect(page.locator("details a")).toHaveAttribute(
    "href",
    "#/sessions/opencode?anchor=ev3",
  );
  await expect(page.getByRole("group", { name: "评价这条记忆" })).toHaveCount(
    1,
  );
  await expect(page.getByRole("dialog")).toBeInViewport({ ratio: 0.95 });
  await page.keyboard.press("Escape");
  await expect(trigger).toBeFocused();
  await page.goto(
    "/tests/frontend/task-memory.html?conversation&status=applied&attached&legacy",
  );
  await trigger.click();
  await expect(page.getByText("这次附带没有可核对的匹配原因。")).toBeVisible();
});

test("会话内更正只改用户编辑的内容，保留其他条目并确认整项撤销", async ({
  page,
}) => {
  await page.goto(
    "/tests/frontend/task-memory.html?conversation&status=applied&multi",
  );
  const button = (name: string) =>
    page.getByRole("button", { name, exact: true });
  await button("记忆 · 已自动记住").click();
  await button("更正").click();
  const field = page.getByRole("textbox", { name: "更正记忆内容 1" });
  await expect(field).toHaveValue("改为 JSON");
  await expect(button("确认更正")).toBeDisabled();
  await field.fill(" ");
  await expect(button("确认更正")).toBeDisabled();
  await field.fill("账单默认改为 XLSX");
  await button("确认更正").click();
  await expect(page.getByText(/已更正项目记忆/)).toBeVisible();
  await expect(page.getByText("账单默认改为 XLSX")).toBeVisible();
  await expect(page.getByText("按上海时区结算")).toBeVisible();
  await expect(page.getByText(/由你更正/)).toHaveCount(1);
  await expect(page.getByRole("link", { name: "查看原文 1" })).toHaveAttribute(
    "href",
    "#/sessions/claude?anchor=ev1",
  );
  await button("撤销整项").click();
  await expect(page.getByText(/共 2 条/)).toBeVisible();
  await button("取消").click();
  await button("撤销整项").click();
  await button("确认撤销整项").click();
  await expect(page.getByText(/已停止自动带入/)).toBeVisible();
  await expect(button("更正")).toHaveCount(0);
});

test("直接更正已附带的记忆后不篡改旧回执，过期和失效来源不能覆盖", async ({
  page,
}) => {
  const open = async (suffix: string) => {
    await page.goto(
      "/tests/frontend/task-memory.html?conversation&status=applied&attached" +
        suffix,
    );
    await page.getByRole("button", { name: "记忆 · 已附带" }).click();
    await page
      .getByRole("button", { name: "这条记忆错了", exact: true })
      .click();
  };
  await open("&unverified");
  await expect(page.getByRole("alert")).toContainText("来源不可用");
  await expect(page.getByRole("textbox")).toHaveCount(0);
  await open("&staleEdit");
  await page.getByRole("textbox").fill("不应保存的旧值");
  await page.getByRole("button", { name: "确认更正" }).click();
  await expect(page.getByRole("alert")).toContainText("未能确认更正结果");
  await expect(page.getByText(/不应保存/)).toHaveCount(0);
  await open("");
  await page.getByRole("textbox").fill("更正后为 XLSX");
  await page.getByRole("button", { name: "确认更正" }).click();
  await expect(page.getByText(/已更正项目记忆/)).toBeVisible();
  await expect(
    page.getByText(/最近一次附带记忆|改为 JSON|更正后为 XLSX/),
  ).toHaveCount(0);
});

test("在记忆详情查看及清除已保存的评价，不撤销记忆", async ({ page }) => {
  await page.goto("/tests/frontend/task-memory.html?status=applied&rated");
  await page.getByRole("button", { name: "查看来源", exact: true }).click();
  const history = page.getByRole("region", { name: "已保存的反馈" });
  await expect(history).toContainText("项目路由 · 此服务版本已停用");
  await history.getByRole("button", { name: "解除服务停用" }).click();
  await expect(history).toHaveCount(0);
  await expect(page.getByText("已清除反馈，记忆内容未变。")).toBeVisible();
  await expect(page.getByRole("button", { name: "更正与补充" })).toBeVisible();
});

test("只评价当前附带记录，允许修改和取消，过期时不乐观更新", async ({
  page,
}) => {
  const path =
    "/tests/frontend/task-memory.html?conversation&status=applied&attached";
  const button = (name: string) =>
    page.getByRole("button", { name, exact: true });
  await page.goto(path);
  await button("记忆 · 已附带").click();
  await button("有帮助").click();
  await expect(button("有帮助")).toHaveAttribute("aria-pressed", "true");
  await button("这次不相关").click();
  await expect(button("有帮助")).toHaveAttribute("aria-pressed", "true");
  await expect(button("这次不相关")).toHaveAttribute("aria-pressed", "true");
  await expect(page.getByText(/只标记了这次引用/)).toBeVisible();
  await button("这次不相关").click();
  await expect(button("这次不相关")).toHaveAttribute("aria-pressed", "false");
  await page.goto(path + "&feedbackFailed");
  await button("记忆 · 已附带").click();
  await button("有帮助").click();
  await expect(page.getByRole("alert")).toContainText("未能保存反馈");
  await expect(button("有帮助")).toHaveAttribute("aria-pressed", "false");
  await button("这次不相关").click();
  await expect(page.getByRole("alert")).toContainText("未能标记这次引用");
  await expect(button("这次不相关")).toHaveAttribute("aria-pressed", "false");
});

test("以后不要使用先确认，项目停用、恢复与服务停用相互独立", async ({
  page,
}) => {
  await page.goto(
    "/tests/frontend/task-memory.html?conversation&status=applied&attached",
  );
  const button = (name: string) =>
    page.getByRole("button", { name, exact: true });
  await button("记忆 · 已附带").click();
  await button("以后不要使用").click();
  await expect(page.getByText(/本项目的所有 Agent/)).toBeVisible();
  await button("取消").click();
  await expect(button("恢复自动使用")).toHaveCount(0);
  await button("以后不要使用").click();
  await button("只停用当前服务版本").click();
  await expect(page.getByText(/此服务版本已停用这条记忆/)).toBeVisible();
  await button("以后不要使用").click();
  await button("在本项目停用此项").click();
  await expect(button("恢复自动使用")).toBeVisible();
  await expect(page.getByRole("link", { name: "OpenCode 原文" })).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(button("记忆 · 已附带")).toContainText("已停用自动带入");
  await button("记忆 · 已附带").click();
  await button("恢复自动使用").click();
  await button("确认恢复").click();
  await expect(button("以后不要使用")).toBeVisible();
  await expect(button("解除服务停用")).toBeVisible();
  await button("解除服务停用").click();
  await expect(button("有帮助")).toHaveAttribute("aria-pressed", "false");
});

test("停用失败不会冒充成功，可从项目详情独立恢复", async ({ page }) => {
  const button = (name: string) =>
    page.getByRole("button", { name, exact: true });
  await page.goto(
    "/tests/frontend/task-memory.html?conversation&status=applied&attached&staleUse",
  );
  await button("记忆 · 已附带").click();
  await button("以后不要使用").click();
  await button("在本项目停用此项").click();
  await expect(page.getByRole("alert")).toContainText("未能更改使用范围");
  await expect(button("恢复自动使用")).toHaveCount(0);
  await page.goto("/tests/frontend/task-memory.html?status=applied&paused");
  await button("项目知识").click();
  await expect(page.getByText(/已停用自动带入 · 可在详情恢复/)).toBeVisible();
  await button("查看来源").click();
  await button("恢复自动使用").click();
  await button("确认恢复").click();
  await expect(button("以后不要使用")).toBeVisible();
  await expect(page.getByLabel("交接预览")).toContainText("改为 JSON");
});

test("停用后更正保留原设置，单次标记不会解除旧版服务限制", async ({ page }) => {
  const button = (name: string) =>
    page.getByRole("button", { name, exact: true });
  await page.goto(
    "/tests/frontend/task-memory.html?conversation&status=applied&attached&rated&paused",
  );
  await button("记忆 · 已附带").click();
  await button("这次不相关").click();
  await expect(button("解除服务停用")).toBeVisible();
  await expect(button("这次不相关")).toHaveAttribute("aria-pressed", "true");
  await button("这条记忆错了").click();
  await expect(page.getByText(/本项目仍停用自动带入/)).toBeVisible();
  await page.getByRole("textbox").fill("以后改为 CSV");
  await button("确认更正").click();
  await expect(page.getByText(/项目停用设置会保留/)).toBeVisible();
});

test("冲突前后值可见，记录更新后不重试撤销", async ({ page }) => {
  await page.goto(
    "/tests/frontend/task-memory.html?conversation&status=conflict",
  );
  await page.getByRole("button", { name: "记忆 · 有新说法" }).click();
  await expect(page.getByText(/原决定 · 原格式 CSV/)).toBeVisible();
  await expect(page.getByText(/新建议 · 改为 JSON/)).toBeVisible();
  await expect(page.getByText("撤销这条记忆")).toHaveCount(0);
  await page.goto(
    "/tests/frontend/task-memory.html?conversation&status=applied&stale",
  );
  await page.getByRole("button", { name: "记忆 · 已自动记住" }).click();
  await page.getByText("撤销这条记忆").click();
  await expect(page.getByRole("alert")).toContainText("未能确认撤销结果");
  await expect(
    page.getByRole("button", { name: "记忆 · 已更新" }),
  ).toBeVisible();
  await expect(page.getByText("撤销这条记忆")).toHaveCount(0);
});

test("新会话丢弃迟到的旧记录，临时与不可核对状态不显示正文", async ({
  page,
}) => {
  await page.goto(
    "/tests/frontend/task-memory.html?conversation&status=applied&slow",
  );
  await page.getByRole("button", { name: "项目记忆" }).click();
  await expect(page.getByText(/正在核对记忆/)).toBeVisible();
  await page.keyboard.press("Escape");
  await page.getByRole("button", { name: "切换会话" }).click();
  await page.getByRole("button", { name: "临时会话" }).click();
  await expect(page.getByText(/临时会话不参与/)).toBeVisible();
  await page.evaluate(() =>
    window.dispatchEvent(new Event("release-activity")),
  );
  await expect(page.getByRole("button", { name: "临时会话" })).toBeVisible();
  await expect(page.getByText(/改为 JSON|撤销这条记忆/)).toHaveCount(0);
  await page.goto("/tests/frontend/task-memory.html?conversation&failure");
  await page.getByRole("button", { name: "项目记忆" }).click();
  await expect(page.getByRole("alert")).toContainText("暂时无法核对");
  await expect(page.getByText(/暂无可核对的记忆记录/)).toHaveCount(0);
});
