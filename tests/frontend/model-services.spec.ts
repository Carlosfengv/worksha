import { expect, test, type Page } from "@playwright/test";

const editor = (page: Page) =>
  page.getByRole("region", { name: "模型服务编辑器", exact: true });

async function openModelService(page: Page, name = "编程服务") {
  const link = page.getByRole("link", { name, exact: true });
  if (!(await link.isVisible())) {
    const back = page.getByRole("button", {
      name: "← 路由与网关",
      exact: true,
    });
    if (await back.isVisible()) await back.click();
  }
  const nav = page.getByRole("complementary", { name: "路由服务导航" });
  const pick = nav.getByRole("button", { name: new RegExp(name) });
  await pick.click();
  await link.click();
  await expect(editor(page)).toBeVisible();
}

async function closeChangedEditor(page: Page) {
  await editor(page).getByRole("button", { name: "取消", exact: true }).click();
  const guard = page.getByRole("dialog", { name: "当前页面含有未保存修改" });
  if (await guard.isVisible())
    await guard.getByRole("button", { name: "放弃未保存修改" }).click();
}

async function enableRoutingPolicy(page: Page) {
  const toggle = page.getByRole("switch", { name: "启用优先级与自动回退" });
  if (!(await toggle.isVisible())) {
    await page.getByText("高级路由策略与发布预览", { exact: true }).click();
  }
  if (!(await toggle.isChecked())) {
    await toggle.click();
  }
}

async function openFallbackParams(page: Page) {
  const access = page.getByRole("switch", {
    name: "上游明确拒绝凭据或模型权限时回退",
  });
  if (!(await access.isVisible())) {
    await page.getByText(/回退触发条件与超时参数/).click();
  }
}

async function openMemberConfig(page: Page, name?: string) {
  const dialog = page.getByRole("dialog").filter({ hasText: "调整显示名称" });
  if (await dialog.isVisible()) return dialog;
  if (name) {
    await page
      .getByRole("button", { name: `配置 ${name}`, exact: true })
      .click();
  } else {
    await page.getByRole("button", { name: /^配置/ }).first().click();
  }
  await expect(dialog).toBeVisible();
  return dialog;
}

async function closeMemberConfig(page: Page) {
  const dialog = page.getByRole("dialog").filter({ hasText: "调整显示名称" });
  if (await dialog.isVisible()) {
    await dialog.getByRole("button", { name: "完成", exact: true }).click();
    await expect(dialog).toHaveCount(0);
  }
}

test("saves opt-in latency settings and shows independently metered probes", async ({
  page,
}) => {
  await page.setViewportSize({ width: 720, height: 760 });
  await page.goto("/tests/frontend/model-services.html?latency=1");
  const trigger = page.getByRole("button", { name: "测速与选路", exact: true });
  await trigger.click();
  const dialog = page.getByRole("dialog", { name: "编程服务 · 测速与选路" });
  const schedule = dialog.getByRole("combobox", { name: "定期测速" });
  const preference = dialog.getByRole("switch", { name: "新轮次按 TTFT 优先" });
  await expect(schedule).toHaveText("关闭");
  await expect(preference).not.toBeChecked();
  await expect(dialog.getByText("暂无探针用量")).toBeVisible();
  expect(await page.evaluate(() => window.modelServiceFixture.actions)).toEqual(
    [],
  );
  await schedule.click();
  await page.getByRole("option", { name: "每 5 分钟", exact: true }).click();
  await preference.click();
  await dialog.getByRole("button", { name: "保存测速设置" }).click();
  await expect(dialog.getByText("已保存测速设置。")).toBeVisible();
  await dialog.getByRole("button", { name: "立即测速" }).click();
  await expect(dialog.getByText("123 ms")).toBeVisible();
  await expect(dialog.getByText("已报告 10 Token")).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(dialog).toHaveCount(0);
  await expect(trigger).toBeFocused();
  await trigger.click();
  await expect(schedule).toHaveText("每 5 分钟");
  await expect(preference).toBeChecked();
  expect(await page.evaluate(() => window.modelServiceFixture.actions)).toEqual(
    ["configure", "measure"],
  );
});

test("publishes explicit access fallback and restores it in the editor", async ({
  page,
}) => {
  await page.goto("/tests/frontend/model-services.html");
  await openModelService(page);
  await enableRoutingPolicy(page);
  await openFallbackParams(page);
  const access = page.getByRole("switch", {
    name: "上游明确拒绝凭据或模型权限时回退",
  });
  await expect(access).not.toBeChecked();
  await access.click();
  await page.getByRole("button", { name: "保存并生效", exact: true }).click();
  await expect(page.getByRole("dialog")).toHaveCount(0);
  expect(
    await page.evaluate(
      () =>
        window.modelServiceFixture.catalog.services[0].routingPolicy
          ?.fallbackOnAccessDenied,
    ),
  ).toBe(true);
  await openModelService(page);
  await enableRoutingPolicy(page);
  await openFallbackParams(page);
  await expect(access).toBeChecked();
  await access.click();
  await page.getByRole("button", { name: "保存并生效", exact: true }).click();
  await expect(page.getByRole("dialog")).toHaveCount(0);
  await openModelService(page);
  await enableRoutingPolicy(page);
  await openFallbackParams(page);
  await expect(access).not.toBeChecked();
});

test("publishes and reopens a child service pinned to its chosen version", async ({
  page,
}) => {
  await page.goto("/tests/frontend/model-services.html?nested=1");
  await page.getByRole("button", { name: /新建路由组/, exact: true }).click();
  await page.getByRole("textbox", { name: "服务名称" }).fill("父服务");
  await page.getByRole("button", { name: "添加子服务", exact: true }).click();
  const memberDialog = page
    .getByRole("dialog")
    .filter({ hasText: "调整显示名称" });
  await expect(memberDialog).toBeVisible();
  const child = memberDialog.getByRole("combobox", { name: "子服务版本" });
  await child.click();
  await page.getByRole("option", { name: "编程服务 · 第 1 版" }).click();
  await expect(
    memberDialog.getByRole("spinbutton", { name: "上下文窗口（Token）" }),
  ).toBeDisabled();
  await expect(
    memberDialog.getByRole("combobox", { name: "添加上游账号" }),
  ).toHaveCount(0);
  await closeMemberConfig(page);
  const publish = page.getByRole("button", { name: "保存并生效", exact: true });
  await expect(publish).toBeEnabled();
  await expect(
    page.getByRole("switch", { name: "启用优先级与自动回退" }),
  ).toBeChecked();
  await publish.click();
  await expect(page.getByRole("dialog")).toHaveCount(0);
  const saved = await page.evaluate(() => ({
    actions: window.modelServiceFixture.actions,
    child: window.modelServiceFixture.catalog.services.find(
      (service) => service.name === "父服务",
    )?.models[0].child,
  }));
  expect(saved.actions).toEqual(["save"]);
  expect(saved.child).toEqual({
    serviceId: "620d7132-b3f3-4e56-8f5a-2c06c8282a01",
    versionId: "70130e70-ef47-4cd7-9b01-2da76b6101d5",
  });
  await openModelService(page, "父服务");
  const reopened = await openMemberConfig(page);
  await expect(
    reopened.getByRole("combobox", { name: "子服务版本" }),
  ).toHaveValue("编程服务 · 第 1 版");
  await closeMemberConfig(page);
});

test("publishes an opted-in intent rule with a fixed classifier account", async ({
  page,
}) => {
  await page.goto("/tests/frontend/model-services.html?upstream-accounts=1");
  await openModelService(page);
  await enableRoutingPolicy(page);
  const classifier = page.getByRole("switch", { name: "启用意图分类" });
  await expect(classifier).not.toBeChecked();
  const memberDialog = await openMemberConfig(page, "Pro");
  await memberDialog.getByRole("combobox", { name: "添加上游账号" }).click();
  await page.getByRole("option", { name: "主账号", exact: true }).click();
  await closeMemberConfig(page);
  await classifier.click();
  await page.getByRole("combobox", { name: "分类模型" }).click();
  await page.getByRole("option", { name: "Pro", exact: true }).click();
  const publish = page.getByRole("button", { name: "保存并生效", exact: true });
  await expect(publish).toBeDisabled();
  await page.getByRole("combobox", { name: "分类账号" }).click();
  await page.getByRole("option", { name: "主账号", exact: true }).click();
  await page.getByRole("button", { name: "添加规则" }).click();
  await page.getByRole("combobox", { name: "规则目标模型" }).click();
  await page.getByRole("option", { name: "Flash", exact: true }).click();
  await page.getByRole("textbox", { name: "请求意图" }).press("End");
  await page.keyboard.insertText("排查错误");
  await publish.click();
  await expect(page.getByRole("dialog")).toHaveCount(0);
  const policy = await page.evaluate(
    () => window.modelServiceFixture.catalog.services[0].routingPolicy,
  );
  expect(policy?.intentClassifier).toMatchObject({
    modelId: "model-pro",
    account: { id: "a8259fd0-66d1-493f-ac6f-12abc5437890", revision: 1 },
  });
  expect(policy?.rules?.[0]).toMatchObject({
    modelId: "model-flash",
    intent: "排查错误",
  });
  await openModelService(page);
  await expect(page.getByRole("combobox", { name: "分类账号" })).toContainText(
    "主账号",
  );
  await classifier.click();
  await publish.click();
  await expect(page.getByRole("dialog")).toHaveCount(0);
  const disabledPolicy = await page.evaluate(
    () => window.modelServiceFixture.catalog.services[0].routingPolicy,
  );
  expect(disabledPolicy?.intentClassifier).toBeUndefined();
  expect(disabledPolicy?.rules?.[0].intent).toBe("排查错误");
});

test("publishes ordered conditions and restores them in the editor", async ({
  page,
}) => {
  await page.goto("/tests/frontend/model-services.html");
  await openModelService(page);
  await enableRoutingPolicy(page);
  await page.getByRole("button", { name: "添加规则" }).click();
  const name = page.getByRole("textbox", { name: "规则名称" });
  await expect(name).toBeFocused();
  await name.press("ControlOrMeta+a");
  await page.keyboard.insertText("OpenCode 工具");
  await page.getByRole("combobox", { name: "规则目标模型" }).click();
  await page.getByRole("option", { name: "Flash", exact: true }).click();
  const publish = page.getByRole("button", { name: "保存并生效", exact: true });
  await expect(publish).toBeDisabled();
  await page.getByRole("combobox", { name: "客户端条件" }).click();
  await expect(
    page.getByRole("option", { name: "OpenCode · 全部客户端", exact: true }),
  ).toBeVisible();
  await expect(
    page.getByRole("option", { name: "OpenCode Desktop", exact: true }),
  ).toBeVisible();
  await page.getByRole("option", { name: "OpenCode CLI", exact: true }).click();
  await page.getByRole("combobox", { name: "工具定义" }).click();
  await page.getByRole("option", { name: "包含可用工具", exact: true }).click();
  const tokens = page.getByRole("spinbutton", { name: /最低输入 Token 数/ });
  await tokens.press("2");
  await page.keyboard.insertText("048");
  await page.getByRole("button", { name: "添加规则" }).click();
  await expect(name).toBeFocused();
  await name.press("ControlOrMeta+a");
  await page.keyboard.insertText("流式聊天");
  await page.getByRole("combobox", { name: "规则目标模型" }).click();
  await page.getByRole("option", { name: "Pro", exact: true }).click();
  await page.getByRole("combobox", { name: "响应方式" }).click();
  await page.getByRole("option", { name: "流式", exact: true }).click();
  await page.getByRole("button", { name: "上移规则" }).click();
  await publish.click();
  await expect(page.getByRole("dialog")).toHaveCount(0);
  const rules = await page.evaluate(
    () => window.modelServiceFixture.catalog.services[0].routingPolicy?.rules,
  );
  expect(rules).toMatchObject([
    { name: "流式聊天", modelId: "model-pro", stream: true },
    {
      name: "OpenCode 工具",
      modelId: "model-flash",
      agent: "opencode-cli",
      tools: true,
      minInputTokens: 2048,
    },
  ]);
  await openModelService(page);
  await page
    .getByRole("button", { name: "OpenCode 工具", exact: true })
    .click();
  await expect(
    page.getByRole("spinbutton", { name: /最低输入 Token 数/ }),
  ).toHaveValue("2048");
  await expect(
    page.getByRole("combobox", { name: "客户端条件" }),
  ).toContainText("OpenCode CLI");
});

test("selects and republishes a project available only to routing", async ({
  page,
}) => {
  await page.goto("/tests/frontend/model-services.html");
  await openModelService(page);
  await enableRoutingPolicy(page);
  await page.getByRole("button", { name: "添加规则" }).click();
  const ruleName = page.getByRole("textbox", { name: "规则名称" });
  await ruleName.fill("OpenCode 2.x 项目规则");
  await page.getByRole("combobox", { name: "规则目标模型" }).click();
  await page.getByRole("option", { name: "Flash", exact: true }).click();
  await page.getByRole("button", { name: "选择项目", exact: true }).click();
  const project = page.getByRole("combobox", { name: "项目条件" });
  await project.fill("opencode-v2");
  await page.getByRole("option", { name: /OpenCode 2.x 项目/ }).click();
  await page.getByRole("button", { name: "保存并生效", exact: true }).click();
  await expect(page.getByRole("dialog")).toHaveCount(0);
  expect(
    await page.evaluate(
      () =>
        window.modelServiceFixture.catalog.services[0].routingPolicy?.rules?.[0]
          ?.projectId,
    ),
  ).toBe(`project:${"2".repeat(64)}`);
  await openModelService(page);
  await page
    .getByRole("button", { name: "OpenCode 2.x 项目规则", exact: true })
    .click();
  await expect(project).toHaveValue(/OpenCode 2.x 项目/);
  await page.evaluate(() => window.modelServiceFixture.revokeRoutingProject());
  await expect(project).toHaveValue("所选项目暂不可用");
});

test("publish upstream account order, weights and affinity", async ({
  page,
}) => {
  await page.goto("/tests/frontend/model-services.html?upstream-accounts=1");
  await openModelService(page);
  await enableRoutingPolicy(page);
  const memberDialog = await openMemberConfig(page, "Pro");
  const picker = memberDialog.getByRole("combobox", { name: "添加上游账号" });
  await picker.click();
  await expect(page.getByRole("option", { name: "暂停账号" })).toHaveCount(0);
  await page.getByRole("option", { name: "主账号" }).click();
  await picker.click();
  await page.getByRole("option", { name: "备用账号" }).click();
  await memberDialog.getByRole("button", { name: "上移 备用账号" }).click();
  await memberDialog.getByRole("combobox", { name: "账号选择策略" }).click();
  await page.getByRole("option", { name: "按权重分配" }).click();
  const weight = memberDialog.getByRole("spinbutton", {
    name: "备用账号 权重",
  });
  await weight.fill("0");
  await closeMemberConfig(page);
  await expect(
    page.getByRole("button", { name: "保存并生效", exact: true }),
  ).toBeDisabled();
  const editWeight = await openMemberConfig(page, "Pro");
  await editWeight.getByRole("spinbutton", { name: "备用账号 权重" }).fill("3");
  await editWeight.getByRole("combobox", { name: "同会话后续轮次" }).click();
  await page.getByRole("option", { name: "优先沿用" }).click();
  await closeMemberConfig(page);
  await openFallbackParams(page);
  await expect(
    page.getByRole("switch", { name: "账号池耗尽后允许跨模型回退" }),
  ).not.toBeChecked();
  await page.getByRole("button", { name: "保存并生效", exact: true }).click();
  await expect(page.getByRole("dialog")).toHaveCount(0);
  const state = await page.evaluate(() => ({
    actions: window.modelServiceFixture.actions,
    pool: window.modelServiceFixture.catalog.services[0].routingPolicy
      ?.accountPools?.[0],
  }));
  expect(state.actions).toEqual([
    "account:b8259fd0-66d1-493f-ac6f-12abc5437890",
    "verify:source-Alpha:a",
    "account:a8259fd0-66d1-493f-ac6f-12abc5437890",
    "verify:source-Alpha:a",
    "save",
  ]);
  expect(state.pool?.accounts.map((a) => a.id)).toEqual([
    "b8259fd0-66d1-493f-ac6f-12abc5437890",
    "a8259fd0-66d1-493f-ac6f-12abc5437890",
  ]);
  expect(state.pool).toMatchObject({
    strategy: "weighted",
    affinity: "prefer",
    weights: { "b8259fd0-66d1-493f-ac6f-12abc5437890": 3 },
  });
  await openModelService(page);
  const reopenedDialog = await openMemberConfig(page, "Pro");
  await reopenedDialog.getByRole("combobox", { name: "账号选择策略" }).click();
  await page
    .getByRole("option", { name: "优先用每小时剩余额度比例高的账号" })
    .click();
  await expect(
    reopenedDialog.getByText(/额度排序当前使用 OpenRouter/),
  ).toBeVisible();
  await expect(
    reopenedDialog.getByText(/按到重置前的剩余时间折算/),
  ).toBeVisible();
  await closeMemberConfig(page);
  await page.getByRole("button", { name: "保存并生效", exact: true }).click();
  await expect(page.getByRole("dialog")).toHaveCount(0);
  const quotaPool = await page.evaluate(
    () =>
      window.modelServiceFixture.catalog.services[0].routingPolicy
        ?.accountPools?.[0],
  );
  expect(quotaPool?.strategy).toBe("quota-pace");
  expect(quotaPool?.weights).toBeUndefined();
});

test("model service list is the default and routing controls are a secondary workspace", async ({
  page,
}) => {
  await page.setViewportSize({ width: 720, height: 560 });
  await page.goto("/tests/frontend/model-services.html");
  const list = page.getByRole("region", { name: "模型服务列表", exact: true });
  const routing = page.getByRole("region", {
    name: "外部路由策略",
    exact: true,
  });
  const create = page.getByRole("button", {
    name: /新建路由组/,
    exact: true,
  });
  await expect(list.getByRole("table")).toBeInViewport();
  await expect(routing).toHaveCount(0);
  await page.getByRole("tab", { name: "外部路由策略", exact: true }).click();
  await expect(page).toHaveURL(/#\/model-services\?tab=routing$/);
  await expect(routing).toBeVisible();
  await expect(list).toHaveCount(0);
  await expect(create).toBeInViewport();
  await page.getByRole("tab", { name: "路由组", exact: true }).click();
  await expect(list.getByRole("table")).toBeVisible();
  await page.getByRole("button", { name: "后退", exact: true }).click();
  await expect(routing).toBeVisible();
});

test("first model service opens supplier setup inline and cancel closes it cleanly", async ({
  page,
}) => {
  await page.goto("/tests/frontend/model-services.html?empty=1&no-sources=1");
  await expect(
    page.getByRole("button", { name: "新建路由组", exact: true }),
  ).toHaveCount(0);
  await page.getByRole("button", { name: "添加供应商", exact: true }).click();
  const dialog = page.getByRole("dialog", { name: "添加模型供应商" });
  await expect(dialog).toBeVisible();
  await dialog.getByRole("button", { name: /^(取消|关闭)$/ }).click();
  await expect(dialog).toHaveCount(0);
  await expect(page).toHaveURL(/#\/model-services$/);
  await expect(
    page.getByRole("button", { name: "添加供应商", exact: true }),
  ).toBeVisible();
});

test("canceling a new model service guards unsaved edits and returns to its collection", async ({
  page,
}) => {
  await page.goto("/tests/frontend/model-services.html?empty=1");
  await page.getByRole("link", { name: "插件中心" }).click();
  await page.getByRole("link", { name: "路由与网关" }).click();
  await page.getByRole("button", { name: "新建路由组", exact: true }).click();
  await page.getByRole("textbox", { name: "服务名称" }).fill("待发布服务");
  await editor(page).getByRole("button", { name: "取消", exact: true }).click();
  const guard = page.getByRole("dialog", { name: "当前页面含有未保存修改" });
  await guard.getByRole("button", { name: "继续编辑" }).click();
  await expect(page.getByRole("textbox", { name: "服务名称" })).toHaveValue(
    "待发布服务",
  );
  await editor(page).getByRole("button", { name: "取消", exact: true }).click();
  await guard.getByRole("button", { name: "放弃未保存修改" }).click();
  await expect(page).toHaveURL(/#\/model-services$/);
  await expect(
    page.getByRole("button", { name: "新建路由组", exact: true }),
  ).toBeVisible();
});

test("create a cross-provider model service and publish capability metadata", async ({
  page,
}) => {
  await page.goto("/tests/frontend/model-services.html?empty=1");
  await expect(
    page.getByRole("region", { name: "模型服务列表" }),
  ).toContainText("尚未创建路由组");
  await page.getByRole("button", { name: /新建路由组/ }).click();
  await page
    .getByRole("textbox", { name: "服务名称", exact: true })
    .fill("研发组");
  await page.getByRole("button", { name: "添加模型" }).click();
  const picker = page.getByRole("dialog", { name: "添加模型" });
  await expect(picker).toBeVisible();
  // Search and filter in the checkbox table dialog
  await picker.getByRole("textbox", { name: "搜索可用模型" }).fill("Alpha");
  await expect(
    picker.getByRole("checkbox", { name: "选择 Alpha / a" }),
  ).toBeVisible();
  await expect(
    picker.getByRole("checkbox", { name: "选择 Beta / b" }),
  ).toHaveCount(0);
  await picker.getByRole("checkbox", { name: "选择 Alpha / a" }).click();
  await picker.getByRole("textbox", { name: "搜索可用模型" }).fill("");
  await picker.getByRole("combobox", { name: "按供应商筛选" }).click();
  await page.getByRole("option", { name: "Beta", exact: true }).click();
  await picker.getByRole("checkbox", { name: "选择 Beta / b" }).click();
  await picker.getByRole("button", { name: "添加已选（2）" }).click();
  await expect(picker).toHaveCount(0);
  // Adding 2+ models automatically enables primary->fallback routing
  await expect(
    page.getByRole("switch", { name: "主力异常时自动切换下一候选" }),
  ).toBeChecked();
  // Customize member 2 (Beta / b) and member 1 (Alpha / a) via on-demand dialog
  const flashDialog = await openMemberConfig(page, "b");
  await flashDialog
    .getByRole("textbox", { name: "显示名称", exact: true })
    .fill("Flash");
  await flashDialog
    .getByRole("spinbutton", { name: "上下文窗口（Token）" })
    .fill("96000");
  await closeMemberConfig(page);
  const proDialog = await openMemberConfig(page, "a");
  await proDialog
    .getByRole("textbox", { name: "显示名称", exact: true })
    .fill("Pro");
  await closeMemberConfig(page);
  await page.getByRole("button", { name: "保存并生效", exact: true }).click();
  await expect(page.getByRole("dialog")).toHaveCount(0);
  await expect(
    page.getByRole("navigation", { name: "资源位置" }),
  ).toContainText("研发组");
  await expect(page.getByText("rev#1", { exact: true })).toBeVisible();
  await page.getByRole("button", { name: "← 路由与网关", exact: true }).click();
  const candidate = page.getByRole("region", { name: "研发组", exact: true });
  await expect(candidate.getByRole("columnheader")).toHaveText([
    "优先级与来源",
    "模型",
    "角色与状态",
  ]);
  await expect(candidate).toContainText("主备自动回退");
  await expect(candidate).toContainText("Alpha");
  await expect(candidate).toContainText("Beta");
  await expect(candidate).toContainText("Pro");
  await expect(candidate).toContainText("Flash");
  const saved = await page.evaluate(
    () => window.modelServiceFixture.catalog.services[0],
  );
  expect(saved.models[1].capabilities.contextWindow).toBe(96000);
  expect(saved.models.map((m) => m.provider.id)).toEqual([
    "source-Alpha",
    "source-Beta",
  ]);
  expect(await page.evaluate(() => window.modelServiceFixture.actions)).toEqual(
    ["verify:source-Alpha:a", "verify:source-Beta:b", "save"],
  );
});

for (const disabled of [false, true]) {
  test(`Claude window accounts for eligible models, disabled large member ${disabled}`, async ({
    page,
  }) => {
    await page.goto(
      `/tests/frontend/model-services.html?agent=claude&adaptive=1${disabled ? "&disabled-large=1" : ""}`,
    );
    await page.getByRole("combobox", { name: /模型连接$/ }).click();
    await page.getByRole("option", { name: "编程服务", exact: true }).click();
    const dialog = page.getByRole("dialog");
    await expect(dialog).toContainText(disabled ? "32,000" : "128,000");
    if (disabled) await expect(dialog).toContainText("窗口较小");
    else await expect(dialog).not.toContainText("窗口较小");
    expect(
      await page.evaluate(() => window.modelServiceFixture.actions),
    ).toEqual([]);
    expect(
      await page.evaluate(
        () => window.modelServiceFixture.catalog.services[0].defaultModelId,
      ),
    ).toBe("model-pro");
  });
}

async function openLegacyService(page: Page, agent: string) {
  await page.goto(
    `/tests/frontend/model-services.html?agent=${agent}&legacy-claude=1`,
  );
  await page.getByRole("combobox", { name: /模型连接$/ }).click();
  await page.getByRole("option", { name: "编程服务", exact: true }).click();
}

test("Claude Desktop applies a verified connection without publishing or raising its limits", async ({
  page,
}) => {
  await openLegacyService(page, "claude-desktop");
  const dialog = page.getByRole("dialog");
  await expect(dialog).toContainText("32,000");
  await expect(dialog).toContainText("窗口较小");
  await expect(dialog).toContainText("api.deepseek.com");
  await expect(dialog).not.toContainText("api.deepseek.com/v1");
  expect(await page.evaluate(() => window.modelServiceFixture.actions)).toEqual(
    [],
  );
  await dialog.getByRole("button", { name: "接入并应用" }).click();
  await expect(dialog).toContainText("实际调用待验证");
  expect(await page.evaluate(() => window.modelServiceFixture.actions)).toEqual(
    [
      "verify:source-Alpha:a",
      "verify:source-Beta:deepseek-flash",
      "prepare-service",
      "apply",
    ],
  );
  expect(
    await page.evaluate(
      () => window.modelServiceFixture.catalog.services[0].revision,
    ),
  ).toBe(1);
  expect(
    await page.evaluate(() =>
      window.modelServiceFixture.catalog.services[0].models.map(
        (m) => m.capabilities.contextWindow,
      ),
    ),
  ).toEqual([32000, 32000]);
});
test("Claude CLI stops on a failed default without changing configuration or service", async ({
  page,
}) => {
  await openLegacyService(page, "claude");
  await page.evaluate(() => {
    window.modelServiceFixture.failVerifyModels = ["a", "deepseek-flash"];
  });
  await page.getByRole("button", { name: "接入并应用" }).click();
  await expect(page.getByRole("dialog")).toContainText(
    "验证失败，已保留原连接",
  );
  expect(await page.evaluate(() => window.modelServiceFixture.actions)).toEqual(
    ["verify:source-Alpha:a"],
  );
  expect(
    await page.evaluate(() => window.modelServiceFixture.config.revision),
  ).toBe("original");
});
test("cancelling a Claude plan has no side effects", async ({ page }) => {
  await openLegacyService(page, "claude");
  await expect(page.getByRole("button", { name: "接入并应用" })).toBeVisible();
  await page.getByRole("button", { name: "取消", exact: true }).click();
  expect(await page.evaluate(() => window.modelServiceFixture.actions)).toEqual(
    [],
  );
  expect(
    await page.evaluate(() => window.modelServiceFixture.transactions),
  ).toEqual([]);
});

test("OpenCode keeps the published DeepSeek window without a Claude recommendation", async ({
  page,
}) => {
  await openLegacyService(page, "opencode");
  await expect(
    page.getByRole("button", { name: "验证并生成预览" }),
  ).toBeVisible();
  await expect(page.getByText("使用 Claude Code 推荐的上下文窗口")).toHaveCount(
    0,
  );
});

test("Claude does not offer a shared update for custom limits, proxies or stale sources", async ({
  page,
}) => {
  await page.goto(
    "/tests/frontend/model-services.html?agent=claude&legacy-claude=1",
  );
  const picker = page.getByRole("combobox", { name: /模型连接$/ });
  await expect(picker).toBeEnabled();
  for (const kind of ["limit", "proxy", "stale"]) {
    await page.evaluate((kind) => {
      const service = window.modelServiceFixture.catalog.services[0];
      service.name = kind;
      const model = service.models[1];
      model.capabilities.maxOutputTokens = kind === "limit" ? 4096 : 8192;
      model.provider.endpoint =
        kind === "proxy"
          ? "https://api.deepseek.com.example.org/v1"
          : "https://api.deepseek.com/v1";
      if (kind === "stale")
        service.models[0].provider = {
          ...service.models[0].provider,
          revision: 0,
        };
      window.dispatchEvent(new Event("model-services-changed"));
    }, kind);
    await picker.click();
    await page.getByRole("option", { name: kind, exact: true }).click();
    await expect(
      page.getByRole("button", { name: "验证并生成预览" }),
    ).toBeVisible();
    await expect(
      page.getByText("使用 Claude Code 推荐的上下文窗口"),
    ).toHaveCount(0);
    await page.getByRole("button", { name: "取消", exact: true }).click();
  }
  expect(await page.evaluate(() => window.modelServiceFixture.actions)).toEqual(
    [],
  );
});

test("previews enrollment using only the model's published upstream accounts", async ({
  page,
}) => {
  await page.goto(
    "/tests/frontend/model-services.html?agent=opencode&upstream-accounts=1&require-account=1",
  );
  await page
    .getByRole("combobox", { name: "OpenCode 模型连接", exact: true })
    .click();
  await page.getByRole("option", { name: "编程服务", exact: true }).click();
  await page.getByRole("button", { name: "验证并生成预览" }).click();
  await expect(
    page.getByRole("button", { name: "写入配置", exact: true }),
  ).toBeEnabled();
  const actions = await page.evaluate(() => window.modelServiceFixture.actions);
  expect(actions.filter((action) => /^(account|verify):/.test(action))).toEqual(
    [
      "account:a8259fd0-66d1-493f-ac6f-12abc5437890",
      "verify:source-Alpha:a",
      "account:b8259fd0-66d1-493f-ac6f-12abc5437890",
      "verify:source-Alpha:a",
      "verify:source-Beta:b",
    ],
  );
});

test("publication preview shows account status and invalidates edited scope", async ({
  page,
}) => {
  await page.setViewportSize({ width: 720, height: 560 });
  await page.goto(
    "/tests/frontend/model-services.html?require-account=1&upstream-accounts=1",
  );
  await openModelService(page);
  const preview = page.getByRole("region", { name: "发布前路由预览" });
  expect(await page.evaluate(() => window.modelServiceFixture.actions)).toEqual(
    [],
  );
  await preview.getByRole("button", { name: "读取预览", exact: true }).click();
  await expect(preview).toContainText("核对时间");
  await expect(preview).toContainText("验证已过期");
  await expect(preview).toContainText("发布时将验证");
  await expect(preview).toContainText("上游限流");
  await expect(preview).toContainText("正在探测额度恢复");
  await expect(preview).toContainText("账号已暂停");
  await expect(preview).toContainText("跨模型回退未开启");

  const entry = preview.getByRole("combobox", { name: "预览入口" });
  await entry.click();
  await page.getByRole("option", { name: "指定模型 · Flash" }).click();
  await expect(preview).toContainText("能力与此入口不匹配");
  await expect(entry).toHaveAttribute("aria-expanded", "false");
  await entry.click();
  await page.getByRole("option", { name: "默认入口 · 未命中规则" }).click();
  await expect(preview).toContainText("跨模型回退未开启");

  await openFallbackParams(page);
  await page
    .getByRole("switch", { name: "账号池耗尽后允许跨模型回退" })
    .click();
  await expect(preview).toContainText("请重新读取预览");
  await expect(preview.getByText("账号已暂停")).toHaveCount(0);
  await page.evaluate(() => {
    window.modelServiceFixture.previewQuota = "recovered";
    window.modelServiceFixture.previewRecovery = "probing";
  });
  await preview.getByRole("button", { name: "重新读取预览" }).click();
  await expect(preview).toContainText("允许回退");
  await expect(preview).toContainText("额度恢复探测通过");
  await expect(preview).toContainText("上游限流，账号恢复探测中");
  expect(await page.evaluate(() => window.modelServiceFixture.actions)).toEqual(
    [
      "preview:default",
      "preview:specified",
      "preview:default",
      "preview:default",
    ],
  );
});

test("publish conflicts preserve the editor and deleting an attached service stays blocked", async ({
  page,
}) => {
  await page.goto("/tests/frontend/model-services.html");
  await openModelService(page);
  await page
    .getByRole("textbox", { name: "服务名称", exact: true })
    .fill("编程服务二");
  await page.evaluate(() => {
    window.modelServiceFixture.failSave = true;
  });
  await page.getByRole("button", { name: "保存并生效", exact: true }).click();
  await expect(editor(page)).toContainText("模型服务已被修改");
  await expect(
    page.getByRole("textbox", { name: "服务名称", exact: true }),
  ).toHaveValue("编程服务二");
  await closeChangedEditor(page);
  await page.evaluate(() => {
    window.modelServiceFixture.inUse = true;
  });
  await openModelService(page);
  await page.getByRole("button", { name: "删除服务", exact: true }).click();
  await page.getByRole("button", { name: "删除服务", exact: true }).click();
  await expect(page.getByRole("dialog")).toContainText("此服务仍被 Agent 接入");
  expect(
    await page.evaluate(
      () => window.modelServiceFixture.catalog.services.length,
    ),
  ).toBe(1);
  await page.evaluate(() => {
    window.modelServiceFixture.inUse = false;
  });
  await page.getByRole("button", { name: "删除服务", exact: true }).click();
  await expect(page.getByRole("dialog")).toHaveCount(0);
  await expect(
    page.getByRole("region", { name: "模型服务列表" }),
  ).toContainText("尚未创建路由组");
});

test("native enrollment blocks running clients, preserves dismissed previews, and restores through a preview", async ({
  page,
}) => {
  await page.goto(
    "/tests/frontend/model-services.html?agent=opencode&running=1",
  );
  await page
    .getByRole("combobox", { name: "OpenCode 模型连接", exact: true })
    .click();
  await page.getByRole("option", { name: "编程服务", exact: true }).click();
  await page.getByRole("button", { name: "验证并生成预览" }).click();
  const apply = page.getByRole("button", { name: "写入配置", exact: true });
  await expect(apply).toBeEnabled();
  await apply.click();
  await expect(page.getByRole("dialog").getByRole("alert")).toContainText(
    "配置未写入",
  );
  expect(
    await page.evaluate(() => window.modelServiceFixture.config.revision),
  ).toBe("original");
  await page.keyboard.press("Escape");
  const history = page.getByRole("region", { name: "配置切换与备份记录" });
  await expect(history).toContainText("待应用");
  await page.evaluate(() => {
    window.modelServiceFixture.processes = 0;
    window.dispatchEvent(new Event("provider-status-changed"));
  });
  const applyPreview = async () => {
    await history
      .getByRole("button", { name: "重启 Agent 并生效", exact: true })
      .click();
    await page
      .getByRole("dialog")
      .getByRole("button", { name: "已退出，应用配置", exact: true })
      .click();
  };
  await applyPreview();
  await expect(page.getByText("默认：Pro", { exact: true })).toBeVisible();
  await expect(
    page.getByRole("status", { name: "OpenCode 当前连接", exact: true }),
  ).toHaveText("模型服务 · 编程服务");
  await page
    .getByRole("button", { name: "预览恢复原配置", exact: true })
    .click();
  await expect(history).toContainText("恢复服务接入前配置");
  expect(
    await page.evaluate(() => window.modelServiceFixture.config.revision),
  ).toBe("installed");
  await applyPreview();
  await expect(
    page.getByText("尚未接入模型服务", { exact: true }),
  ).toBeVisible();
});

test("small window keeps model fields and publish actions reachable and recovers from read errors", async ({
  page,
}) => {
  await page.setViewportSize({ width: 720, height: 560 });
  await page.goto("/tests/frontend/model-services.html");
  await openModelService(page);
  await page.getByRole("button", { name: "设为主力", exact: true }).click();
  await page.getByRole("button", { name: "保存并生效", exact: true }).click();
  await expect(page.getByRole("dialog")).toHaveCount(0);
  expect(
    await page.evaluate(
      () => window.modelServiceFixture.catalog.services[0].defaultModelId,
    ),
  ).toBe("model-flash");
  expect(
    await page.evaluate(
      () => document.documentElement.scrollWidth <= innerWidth,
    ),
  ).toBe(true);
  await page.getByRole("button", { name: "← 路由与网关", exact: true }).click();
  await page.evaluate(() => {
    window.modelServiceFixture.failRead = true;
  });
  await page.getByRole("button", { name: "重新读取", exact: true }).click();
  await expect(page.getByRole("alert")).toContainText("服务目录读取失败");
  await expect(page.getByRole("button", { name: /新建路由组/ })).toBeDisabled();
  await page.evaluate(() => {
    window.modelServiceFixture.failRead = false;
  });
  await page.getByRole("button", { name: "重新读取", exact: true }).click();
  await expect(page.getByRole("button", { name: /新建路由组/ })).toBeEnabled();
});

test("unreadable installed configurations keep their unknown connection state", async ({
  page,
}) => {
  await page.goto("/tests/frontend/model-services.html");
  await page.evaluate(() => {
    const service = window.modelServiceFixture.catalog.services[0];
    window.modelServiceFixture.catalog.attachments.push({
      bindingId: "unknown-binding",
      serviceId: service.id,
      installed: service,
      agentId: "claude",
      localEndpoint: "http://127.0.0.1:1/gateway/unknown",
      attached: false,
      referenced: false,
      configurationUnknown: true,
      directorySyncRequired: false,
    });
  });
  await page.getByRole("button", { name: "重新读取", exact: true }).click();
  await expect(
    page.getByRole("region", { name: "编程服务", exact: true }),
  ).toContainText("有配置未知");
});

test("routing priority and per-model limits publish without rewriting the model catalog", async ({
  page,
}) => {
  await page.goto("/tests/frontend/model-services.html");
  await openModelService(page);
  await enableRoutingPolicy(page);
  await page
    .getByRole("button", { name: "提高 Flash 优先级", exact: true })
    .click();
  await expect(
    page.getByRole("row").filter({ hasText: "Flash" }),
  ).toContainText("主力");
  await openFallbackParams(page);
  await page.getByRole("spinbutton", { name: "最多尝试候选" }).fill("2");
  const memberDialog = await openMemberConfig(page, "Pro");
  await memberDialog
    .getByRole("spinbutton", { name: "来源模型最大并发" })
    .fill("3");
  await closeMemberConfig(page);
  await page.getByRole("button", { name: "保存并生效", exact: true }).click();
  await expect(page.getByRole("dialog")).toHaveCount(0);
  const saved = await page.evaluate(
    () => window.modelServiceFixture.catalog.services[0],
  );
  expect(saved.defaultModelId).toBe("model-flash");
  expect(saved.models.map((m) => m.id)).toEqual(["model-pro", "model-flash"]);
  expect(saved.routingPolicy?.order).toEqual(["model-flash", "model-pro"]);
  expect(saved.routingPolicy?.enabled).toBe(true);
  expect(saved.routingPolicy?.maxAttempts).toBe(2);
  expect(saved.routingPolicy?.limits[0].maxConcurrent).toBe(3);
  expect(await page.evaluate(() => window.modelServiceFixture.actions)).toEqual(
    ["save"],
  );
});

test("cooldown state remains distinct from unavailable status metadata", async ({
  page,
}) => {
  await page.goto("/tests/frontend/model-services.html");
  await page.evaluate(() => {
    window.modelServiceFixture.catalog.routingHealth = [
      {
        serviceId: "fixture-service",
        modelId: "model-pro",
        status: {
          state: "cooling",
          untilMs: Date.now() + 10000,
          reason: "upstream_rate_limit",
        },
      },
    ];
  });
  await page.getByRole("button", { name: "重新读取", exact: true }).click();
  const candidates = page.getByRole("region", {
    name: "编程服务",
    exact: true,
  });
  await expect(candidates).toContainText("冷却熔断");
  for (const [state, label] of [
    ["waitingForProbe", "恢复待探测"],
    ["probing", "恢复探测中"],
  ] as const) {
    await page.evaluate((phase) => {
      const [primary] = window.modelServiceFixture.catalog.routingHealth!;
      primary.status.state = phase;
      primary.status.untilMs = Date.now() - 1000;
    }, state);
    await page.getByRole("button", { name: "重新读取", exact: true }).click();
    await expect(candidates).toContainText(label);
    await expect(candidates).not.toContainText("冷却熔断");
  }
});

test("dismissed service previews resume without preparing or verifying a second time", async ({
  page,
}) => {
  await page.goto("/tests/frontend/model-services.html?agent=opencode");
  await page
    .getByRole("combobox", { name: "OpenCode 模型连接", exact: true })
    .click();
  await page.getByRole("option", { name: "编程服务", exact: true }).click();
  await page
    .getByRole("button", { name: "验证并生成预览", exact: true })
    .click();
  await expect(
    page.getByRole("button", { name: "写入配置", exact: true }),
  ).toBeEnabled();
  const actions = await page.evaluate(() => [
    ...window.modelServiceFixture.actions,
  ]);
  await page.keyboard.press("Escape");
  await expect(page.getByText("有未完成的切换", { exact: true })).toBeVisible();
  await expect(
    page.getByRole("combobox", { name: "OpenCode 模型连接", exact: true }),
  ).toBeDisabled();
  await page.getByRole("button", { name: "继续处理", exact: true }).click();
  await expect(
    page.getByRole("button", { name: "写入配置", exact: true }),
  ).toBeEnabled();
  expect(await page.evaluate(() => window.modelServiceFixture.actions)).toEqual(
    actions,
  );
  await page.getByRole("button", { name: "写入配置", exact: true }).click();
  await page.getByRole("button", { name: "完成", exact: true }).click();
  await expect(page.getByText("默认：Pro", { exact: true })).toBeVisible();
  await expect(page.getByText("有未完成的切换", { exact: true })).toHaveCount(
    0,
  );
  expect(
    await page.evaluate(
      () =>
        window.modelServiceFixture.actions.filter(
          (a) => a === "prepare-service",
        ).length,
    ),
  ).toBe(1);
});

test("existing previews can be cancelled without changing the native config and release the service picker", async ({
  page,
}) => {
  await page.goto(
    "/tests/frontend/model-services.html?agent=opencode&pending=1",
  );
  await expect(page.getByText("有未完成的切换", { exact: true })).toBeVisible();
  await expect(
    page.getByRole("combobox", { name: "OpenCode 模型连接", exact: true }),
  ).toBeDisabled();
  await page
    .getByRole("button", { name: "撤销待应用切换", exact: true })
    .click();
  await expect(
    page.getByRole("combobox", { name: "OpenCode 模型连接", exact: true }),
  ).toBeEnabled();
  expect(
    await page.evaluate(() => window.modelServiceFixture.config.revision),
  ).toBe("original");
  expect(
    await page.evaluate(() => window.modelServiceFixture.transactions[0].state),
  ).toBe("cancelled");
});

test("a legacy pending transaction still exposes cancellation instead of trapping the picker", async ({
  page,
}) => {
  await page.goto(
    "/tests/frontend/model-services.html?agent=opencode&pending=1&legacy=1",
  );
  await expect(page.getByText("有未完成的切换", { exact: true })).toBeVisible();
  await expect(
    page.getByRole("button", { name: "继续处理", exact: true }),
  ).toHaveCount(0);
  await page
    .getByRole("button", { name: "撤销待应用切换", exact: true })
    .click();
  await expect(
    page.getByRole("combobox", { name: "OpenCode 模型连接", exact: true }),
  ).toBeEnabled();
  expect(
    await page.evaluate(() => window.modelServiceFixture.config.revision),
  ).toBe("original");
});

test("lost publish reply stays uncertain, locks the draft and queries the original receipt without another verification", async ({
  page,
}) => {
  await page.goto("/tests/frontend/model-services.html");
  await openModelService(page);
  const memberDialog = await openMemberConfig(page, "Pro");
  await memberDialog
    .getByRole("spinbutton", { name: "上下文窗口（Token）" })
    .fill("64000");
  await closeMemberConfig(page);
  await page.evaluate(() => {
    window.modelServiceFixture.loseCommitReply = true;
    window.modelServiceFixture.failOperationRead = true;
  });
  await page.getByRole("button", { name: "保存并生效", exact: true }).click();
  const dialog = editor(page);
  await expect(dialog).toContainText("原操作结果尚未确认");
  await expect(
    dialog.getByRole("button", { name: "保存并生效", exact: true }),
  ).toBeDisabled();
  await expect(
    dialog.getByRole("button", { name: "配置 Pro", exact: true }),
  ).toBeDisabled();
  expect(await dialog.getByText("未发布", { exact: true }).count()).toBe(0);
  expect(await page.evaluate(() => window.modelServiceFixture.actions)).toEqual(
    ["verify:source-Alpha:a", "save"],
  );
  const stored = await page.evaluate(
    () =>
      Object.entries(localStorage).find(([key]) =>
        key.startsWith("local-agent.model-service-operation.v1."),
      )?.[1],
  );
  expect(stored).toBeTruthy();
  expect(stored).not.toContain("http://");
  expect(stored).not.toContain("credentialRef");
  await page.evaluate(() => {
    window.modelServiceFixture.failOperationRead = false;
  });
  await dialog
    .getByRole("button", { name: "查询原操作结果", exact: true })
    .click();
  await expect(dialog).toContainText("rev#3");
  await expect(
    dialog.getByRole("button", { name: "保存并生效", exact: true }),
  ).toBeEnabled();
  expect(await page.evaluate(() => window.modelServiceFixture.actions)).toEqual(
    ["verify:source-Alpha:a", "save"],
  );
});

test("reload retains the frozen request, performs no write on mount and retries only the same operation ID", async ({
  page,
}) => {
  await page.goto("/tests/frontend/model-services.html?write-recovery=1");
  await openModelService(page);
  const memberDialog = await openMemberConfig(page, "Pro");
  await memberDialog
    .getByRole("spinbutton", { name: "上下文窗口（Token）" })
    .fill("64000");
  await closeMemberConfig(page);
  await page.evaluate(() => {
    window.modelServiceFixture.dropBeforeCommit = true;
    window.modelServiceFixture.failOperationRead = true;
  });
  await page.getByRole("button", { name: "保存并生效", exact: true }).click();
  await expect(editor(page)).toContainText("原操作结果尚未确认");
  const id = await page.evaluate(
    () => window.modelServiceFixture.operationAttempts[0],
  );
  await page.reload();
  const recovery = page.getByRole("region", { name: "模型服务操作核查" });
  await expect(recovery).toContainText(id);
  expect(await page.evaluate(() => window.modelServiceFixture.actions)).toEqual(
    [],
  );
  expect(
    await page.evaluate(() => window.modelServiceFixture.operationAttempts),
  ).toEqual([]);
  await recovery
    .getByRole("button", { name: "核查已保存的操作", exact: true })
    .click();
  await expect(recovery).toContainText("原操作结果尚未确认");
  expect(await page.evaluate(() => window.modelServiceFixture.actions)).toEqual(
    [],
  );
  await recovery
    .getByRole("button", { name: "重试已保存的原操作", exact: true })
    .click();
  await expect(recovery).toContainText("原发布已提交");
  expect(
    await page.evaluate(() => window.modelServiceFixture.operationAttempts),
  ).toEqual([id]);
  expect(await page.evaluate(() => window.modelServiceFixture.actions)).toEqual(
    ["save"],
  );
  expect(
    await page.evaluate(
      () =>
        window.modelServiceFixture.catalog.services[0].models[0].capabilities
          .contextWindow,
    ),
  ).toBe(64000);
});

test("a lost deletion reply is recovered from its receipt and never deletes again", async ({
  page,
}) => {
  await page.goto("/tests/frontend/model-services.html?write-recovery=1");
  await page.evaluate(() => {
    window.modelServiceFixture.loseCommitReply = true;
    window.modelServiceFixture.failOperationRead = true;
  });
  await openModelService(page);
  await page.getByRole("button", { name: "删除服务", exact: true }).click();
  await page.getByRole("button", { name: "删除服务", exact: true }).click();
  await expect(page.getByRole("dialog")).toContainText("原操作结果尚未确认");
  await page.reload();
  const recovery = page.getByRole("region", { name: "模型服务操作核查" });
  await recovery
    .getByRole("button", { name: "核查已保存的操作", exact: true })
    .click();
  await expect(recovery).toContainText("原删除已提交");
  expect(await page.evaluate(() => window.modelServiceFixture.actions)).toEqual(
    [],
  );
  expect(
    await page.evaluate(() => window.modelServiceFixture.catalog.services),
  ).toEqual([]);
});

test("an old backend is detected before model verification or a legacy write", async ({
  page,
}) => {
  await page.goto("/tests/frontend/model-services.html?legacy-write=1");
  await openModelService(page);
  const memberDialog = await openMemberConfig(page, "Pro");
  await memberDialog
    .getByRole("spinbutton", { name: "上下文窗口（Token）" })
    .fill("64000");
  await closeMemberConfig(page);
  await page.getByRole("button", { name: "保存并生效", exact: true }).click();
  await expect(editor(page)).toContainText("当前后台不支持模型服务结果核查");
  expect(await page.evaluate(() => window.modelServiceFixture.actions)).toEqual(
    [],
  );
  expect(
    await page.evaluate(() => window.modelServiceFixture.operationAttempts),
  ).toEqual([]);
});

test("a pending operation added during verification prevents a second submission", async ({
  page,
}) => {
  await page.goto("/tests/frontend/model-services.html");
  await openModelService(page);
  const memberDialog = await openMemberConfig(page, "Pro");
  await memberDialog
    .getByRole("spinbutton", { name: "上下文窗口（Token）" })
    .fill("64000");
  await closeMemberConfig(page);
  await page.evaluate(() => {
    window.modelServiceFixture.holdVerification = true;
  });
  await page.getByRole("button", { name: "保存并生效", exact: true }).click();
  await expect
    .poll(() => page.evaluate(() => window.modelServiceFixture.actions.length))
    .toBe(1);
  const pending = await page.evaluate(() => {
    const request = {
      storeId: window.modelServiceFixture.catalog.writeProtocol!.storeId,
      operationId: crypto.randomUUID(),
      action: {
        kind: "delete",
        serviceId: "fixture-service",
        expectedRevision: 1,
      },
    };
    const key = "local-agent.model-service-operation.v1." + request.operationId;
    const raw = JSON.stringify(request);
    localStorage.setItem(key, raw);
    window.modelServiceFixture.releaseVerification();
    return { key, raw };
  });
  await expect(editor(page)).toContainText("此服务已有待核查操作");
  expect(
    await page.evaluate(() => window.modelServiceFixture.operationAttempts),
  ).toEqual([]);
  expect(
    await page.evaluate((key) => localStorage.getItem(key), pending.key),
  ).toBe(pending.raw);
});

test("publishing requires the original request to survive local storage readback", async ({
  page,
}) => {
  await page.goto("/tests/frontend/model-services.html");
  await openModelService(page);
  const memberDialog = await openMemberConfig(page, "Pro");
  await memberDialog
    .getByRole("spinbutton", { name: "上下文窗口（Token）" })
    .fill("64000");
  await closeMemberConfig(page);
  await page.evaluate(() => {
    const save = Storage.prototype.setItem;
    Storage.prototype.setItem = function (key, value) {
      if (!key.startsWith("local-agent.model-service-operation.v1."))
        save.call(this, key, value);
    };
  });
  await page.getByRole("button", { name: "保存并生效", exact: true }).click();
  await expect(editor(page)).toContainText("原请求未能完整保存");
  expect(
    await page.evaluate(() => window.modelServiceFixture.operationAttempts),
  ).toEqual([]);
});

test("confirming an original receipt preserves recovery metadata changed during the request", async ({
  page,
}) => {
  await page.goto("/tests/frontend/model-services.html");
  await openModelService(page);
  const memberDialog = await openMemberConfig(page, "Pro");
  await memberDialog
    .getByRole("spinbutton", { name: "上下文窗口（Token）" })
    .fill("64000");
  await closeMemberConfig(page);
  await page.evaluate(() => {
    window.modelServiceFixture.loseCommitReply = true;
    window.modelServiceFixture.failOperationRead = true;
  });
  await page.getByRole("button", { name: "保存并生效", exact: true }).click();
  await expect(editor(page)).toContainText("原操作结果尚未确认");
  const changed = await page.evaluate(() => {
    const [key, raw] = Object.entries(localStorage).find(([key]) =>
      key.startsWith("local-agent.model-service-operation.v1."),
    )!;
    const request = JSON.parse(raw);
    request.action.draft.name = "另一个待核查请求";
    const replacement = JSON.stringify(request);
    localStorage.setItem(key, replacement);
    window.modelServiceFixture.failOperationRead = false;
    return { key, raw: replacement };
  });
  await page
    .getByRole("region", { name: "模型服务编辑器" })
    .getByRole("button", { name: "查询原操作结果", exact: true })
    .click();
  await expect(page.getByRole("dialog")).toHaveCount(0);
  expect(
    await page.evaluate((key) => localStorage.getItem(key), changed.key),
  ).toBe(changed.raw);
});

test("unmounting while verifying does not verify the next model or submit", async ({
  page,
}) => {
  await page.goto("/tests/frontend/model-services.html");
  await openModelService(page);
  const proDialog = await openMemberConfig(page, "Pro");
  await proDialog
    .getByRole("spinbutton", { name: "上下文窗口（Token）" })
    .fill("64000");
  await closeMemberConfig(page);
  const flashDialog = await openMemberConfig(page, "Flash");
  await flashDialog
    .getByRole("spinbutton", { name: "上下文窗口（Token）" })
    .fill("128000");
  await closeMemberConfig(page);
  await page.evaluate(() => {
    window.modelServiceFixture.holdVerification = true;
  });
  await page.getByRole("button", { name: "保存并生效", exact: true }).click();
  await expect
    .poll(() => page.evaluate(() => window.modelServiceFixture.actions.length))
    .toBe(1);
  await page.evaluate(() => {
    window.modelServiceFixture.unmountView();
    window.modelServiceFixture.releaseVerification();
  });
  await page.evaluate(() => new Promise((resolve) => setTimeout(resolve, 40)));
  expect(await page.evaluate(() => window.modelServiceFixture.actions)).toEqual(
    ["verify:source-Alpha:a"],
  );
  expect(
    await page.evaluate(() => window.modelServiceFixture.operationAttempts),
  ).toEqual([]);
});

test("pending requests cannot be replayed into a different database and retain their original scope", async ({
  page,
}) => {
  await page.goto("/tests/frontend/model-services.html");
  await openModelService(page);
  const memberDialog = await openMemberConfig(page, "Pro");
  await memberDialog
    .getByRole("spinbutton", { name: "上下文窗口（Token）" })
    .fill("64000");
  await closeMemberConfig(page);
  await page.evaluate(() => {
    window.modelServiceFixture.dropBeforeCommit = true;
    window.modelServiceFixture.failOperationRead = true;
  });
  await page.getByRole("button", { name: "保存并生效", exact: true }).click();
  const dialog = editor(page);
  await expect(dialog).toContainText("原操作结果尚未确认");
  await page.evaluate(() => {
    window.modelServiceFixture.failOperationRead = false;
    window.modelServiceFixture.catalog.writeProtocol!.storeId =
      "00000000-0000-4000-8000-000000000002";
  });
  await dialog
    .getByRole("button", { name: "按原编号重试", exact: true })
    .click();
  await expect(dialog).toContainText("另一个本机数据库");
  expect(
    await page.evaluate(
      () => window.modelServiceFixture.operationAttempts.length,
    ),
  ).toBe(1);
  expect(await page.evaluate(() => window.modelServiceFixture.actions)).toEqual(
    ["verify:source-Alpha:a"],
  );
  await page.evaluate(() => {
    window.modelServiceFixture.catalog.writeProtocol!.storeId =
      "00000000-0000-4000-8000-000000000001";
  });
  await dialog
    .getByRole("button", { name: "按原编号重试", exact: true })
    .click();
  await expect(dialog).toContainText("rev#3");
  await expect(
    dialog.getByRole("button", { name: "保存并生效", exact: true }),
  ).toBeEnabled();
  const attempts = await page.evaluate(
    () => window.modelServiceFixture.operationAttempts,
  );
  expect(attempts).toHaveLength(2);
  expect(attempts[0]).toBe(attempts[1]);
  expect(await page.evaluate(() => window.modelServiceFixture.actions)).toEqual(
    ["verify:source-Alpha:a", "save"],
  );
});

for (const action of ["publish", "delete"] as const) {
  test(`${action} retains the dialog origin when the backend changes before its first submission`, async ({
    page,
  }) => {
    await page.goto("/tests/frontend/model-services.html");
    await openModelService(page);
    if (action === "delete")
      await page.getByRole("button", { name: "删除服务", exact: true }).click();
    if (action === "publish") {
      await page
        .getByRole("textbox", { name: "服务名称", exact: true })
        .fill("A库草稿");
      const memberDialog = await openMemberConfig(page, "Pro");
      await memberDialog
        .getByRole("spinbutton", { name: "上下文窗口（Token）" })
        .fill("64000");
      await closeMemberConfig(page);
    }
    await page.evaluate(() => {
      const catalog = window.modelServiceFixture.catalog;
      catalog.writeProtocol!.storeId = "00000000-0000-4000-8000-000000000002";
      catalog.services[0].name = "B库同号服务";
      window.dispatchEvent(new Event("model-services-changed"));
    });
    await expect(
      page.getByRole("navigation", { name: "资源位置", includeHidden: true }),
    ).toContainText("B库同号服务");
    const dialog =
      action === "publish" ? editor(page) : page.getByRole("dialog");
    await dialog
      .getByRole("button", {
        name: action === "publish" ? "保存并生效" : "删除服务",
        exact: true,
      })
      .click();
    await expect(dialog).toContainText("另一个本机数据库");
    if (action === "publish")
      await expect(
        dialog.getByRole("textbox", { name: "服务名称", exact: true }),
      ).toHaveValue("A库草稿");
    else await expect(dialog).toContainText("删除“编程服务”");
    expect(
      await page.evaluate(() => window.modelServiceFixture.actions),
    ).toEqual([]);
    expect(
      await page.evaluate(() => window.modelServiceFixture.operationAttempts),
    ).toEqual([]);
    expect(
      await page.evaluate(() =>
        Object.keys(localStorage).filter((key) =>
          key.startsWith("local-agent.model-service-operation.v1."),
        ),
      ),
    ).toEqual([]);
    await page.evaluate(() => {
      const catalog = window.modelServiceFixture.catalog;
      catalog.writeProtocol!.storeId = "00000000-0000-4000-8000-000000000001";
      catalog.services[0].name = "编程服务";
      window.dispatchEvent(new Event("model-services-changed"));
    });
    await expect(
      page.getByRole("navigation", { name: "资源位置", includeHidden: true }),
    ).toContainText("编程服务");
    await dialog
      .getByRole("button", {
        name: action === "publish" ? "保存并生效" : "删除服务",
        exact: true,
      })
      .click();
    if (action === "delete") await expect(dialog).toHaveCount(0);
    else
      await expect(
        dialog.getByRole("textbox", { name: "服务名称" }),
      ).toHaveValue("A库草稿");
    expect(
      await page.evaluate(() => window.modelServiceFixture.actions),
    ).toEqual(
      action === "publish" ? ["verify:source-Alpha:a", "save"] : ["delete"],
    );
  });
}

test("a dialog opened without a database identity cannot adopt one after a protocol upgrade", async ({
  page,
}) => {
  await page.goto("/tests/frontend/model-services.html?legacy-write=1");
  await openModelService(page);
  await page
    .getByRole("textbox", { name: "服务名称", exact: true })
    .fill("未确认来源的草稿");
  await page.evaluate(() => {
    const catalog = window.modelServiceFixture.catalog;
    catalog.writeProtocol = {
      version: 1,
      storeId: "00000000-0000-4000-8000-000000000001",
      receiptLimit: 256,
    };
    catalog.services[0].name = "新后台目录";
    window.dispatchEvent(new Event("model-services-changed"));
  });
  await expect(
    page.getByRole("navigation", { name: "资源位置" }),
  ).toContainText("新后台目录");
  const dialog = editor(page);
  await dialog.getByRole("button", { name: "保存并生效", exact: true }).click();
  await expect(dialog).toContainText("无法确认草稿所属后台");
  await expect(
    dialog.getByRole("textbox", { name: "服务名称", exact: true }),
  ).toHaveValue("未确认来源的草稿");
  expect(await page.evaluate(() => window.modelServiceFixture.actions)).toEqual(
    [],
  );
  expect(
    await page.evaluate(() => window.modelServiceFixture.operationAttempts),
  ).toEqual([]);
  await closeChangedEditor(page);
  await openModelService(page, "新后台目录");
  await page.getByRole("button", { name: "保存并生效", exact: true }).click();
  await expect(dialog).toContainText("rev#3");
  await expect(
    dialog.getByRole("button", { name: "保存并生效", exact: true }),
  ).toBeEnabled();
  expect(await page.evaluate(() => window.modelServiceFixture.actions)).toEqual(
    ["save"],
  );
});

test("receipt parsing rejects identity, scope, revision, null and malformed nested capabilities", async ({
  page,
}) => {
  await page.goto("/tests/frontend/model-services.html");
  const results = await page.evaluate(() => {
    const fixture = window.modelServiceFixture,
      s = fixture.catalog.services[0];
    const request = {
      storeId: fixture.catalog.writeProtocol!.storeId,
      operationId: crypto.randomUUID(),
      action: {
        kind: "save" as const,
        draft: {
          id: s.id,
          revision: s.revision - 1,
          name: s.name,
          defaultModelId: s.defaultModelId,
          routingPolicy: s.routingPolicy,
          models: s.models.map((m) => ({
            id: m.id,
            name: m.name,
            providerId: m.provider.id,
            model: m.provider.model,
            capabilities: m.capabilities,
          })),
        },
      },
    };
    const receipt = {
      apiVersion: 1 as const,
      storeId: request.storeId,
      operationId: request.operationId,
      action: "save" as const,
      serviceId: s.id,
      committedRevision: s.revision,
      service: s,
    };
    fixture.parseReceipt(receipt, request);
    const variants: unknown[] = [
      { ...receipt, operationId: crypto.randomUUID() },
      { ...receipt, storeId: crypto.randomUUID() },
      { ...receipt, committedRevision: "1" },
      { ...receipt, committedRevision: Number.MAX_SAFE_INTEGER + 1 },
      { ...receipt, apiVersion: 2 },
      { ...receipt, service: null },
      { ...receipt, service: { ...s, models: [] } },
      {
        ...receipt,
        service: {
          ...s,
          models: s.models.map((m) => ({
            ...m,
            capabilities: { ...m.capabilities, tools: "yes" },
          })),
        },
      },
    ];
    return variants.map((value) => {
      try {
        fixture.parseReceipt(value, request);
        return false;
      } catch (error) {
        const e = error as { code: string; outcomeUnknown: boolean };
        return e.code === "transport_invalid_response" && e.outcomeUnknown;
      }
    });
  });
  expect(results).toEqual(Array(8).fill(true));
});

test("unreadable recovery metadata remains visible and never triggers a verification or write", async ({
  page,
}) => {
  await page.addInitScript(() =>
    localStorage.setItem(
      "local-agent.model-service-operation.v1.00000000-0000-4000-8000-000000000009",
      "{invalid-fixture",
    ),
  );
  await page.goto("/tests/frontend/model-services.html");
  await expect(
    page.getByRole("region", { name: "模型服务操作核查" }),
  ).toContainText("操作恢复记录不可读取");
  await openModelService(page);
  const memberDialog = await openMemberConfig(page, "Pro");
  await memberDialog
    .getByRole("spinbutton", { name: "上下文窗口（Token）" })
    .fill("64000");
  await closeMemberConfig(page);
  await page.getByRole("button", { name: "保存并生效", exact: true }).click();
  await expect(editor(page)).toContainText("恢复记录不可读取");
  expect(await page.evaluate(() => window.modelServiceFixture.actions)).toEqual(
    [],
  );
  expect(
    await page.evaluate(() => window.modelServiceFixture.operationAttempts),
  ).toEqual([]);
});

test("shows a stale single alias as requiring sync and previews the larger window on service selection", async ({
  page,
}) => {
  await page.goto(
    "/tests/frontend/model-services.html?agent=opencode&slot=1&stale-limit=1&adaptive=1",
  );
  await expect(page.getByText(/目录待同步/)).toBeVisible();
  await expect(
    page.getByRole("button", { name: "同步模型目录" }),
  ).toBeVisible();
  await expect(page.getByText("同步多模型菜单（可选）")).toHaveCount(0);
  await page.getByRole("combobox", { name: /模型连接$/ }).click();
  await page.getByRole("option", { name: "编程服务", exact: true }).click();
  const dialog = page.getByRole("dialog");
  await expect(dialog).toContainText("128,000");
  await expect(
    dialog.getByRole("button", { name: "验证并生成预览" }),
  ).toBeVisible();
  expect(await page.evaluate(() => window.modelServiceFixture.actions)).toEqual(
    [],
  );
});

test("hot-switches an attached gateway slot between model services without rewriting config", async ({
  page,
}) => {
  await page.goto("/tests/frontend/model-services.html?slot=1");
  await openModelService(page, "极速服务");
  await page.getByRole("button", { name: "分配给 Agent", exact: true }).click();
  await expect(page.getByText("免重启", { exact: true })).toHaveCount(0);
  await page.getByRole("button", { name: /OpenCode/ }).click();
  const dialog = page.getByRole("dialog");
  await expect(dialog).toContainText("热切换模型服务（免重启）");
  await dialog.getByRole("button", { name: "验证并热切换" }).click();
  await expect(dialog).toContainText("已热切换模型服务（无需重启）");
  expect(await page.evaluate(() => window.modelServiceFixture.actions)).toEqual(
    ["verify:source-Beta:b", "rebind"],
  );
});

test("falls back to directory sync when hot-switch rejects due to narrower capabilities", async ({
  page,
}) => {
  await page.goto("/tests/frontend/model-services.html?slot=1");
  await page.evaluate(() => {
    window.modelServiceFixture.failRebindSyncRequired = true;
  });
  await openModelService(page, "极速服务");
  await page.getByRole("button", { name: "分配给 Agent", exact: true }).click();
  await page.getByRole("button", { name: /OpenCode/ }).click();
  const dialog = page.getByRole("dialog");
  await dialog.getByRole("button", { name: "验证并热切换" }).click();
  const fallback = dialog.getByRole("button", {
    name: "改用目录同步（需重启）",
  });
  await expect(fallback).toBeVisible();
  await fallback.click();
  await expect(
    dialog.getByRole("button", { name: "验证并生成预览" }),
  ).toBeVisible();
});

test("uses the host-approved fallback after an offline preferred model without changing the selected service", async ({
  page,
}) => {
  await page.goto(
    "/tests/frontend/model-services.html?agent=opencode&adaptive=1&outage=1",
  );
  await page.evaluate(() => {
    window.modelServiceFixture.failVerifyModels = ["a"];
  });
  await page
    .getByRole("combobox", { name: "OpenCode 模型连接", exact: true })
    .click();
  await page.getByRole("option", { name: "编程服务", exact: true }).click();
  const dialog = page.getByRole("dialog");
  await expect(dialog).toContainText("128,000");
  await dialog.getByRole("button", { name: "验证并生成预览" }).click();
  await expect(dialog).toContainText("首选暂不可用，优先使用「Flash」");
  await expect(dialog).toContainText("符合条件的新轮次会自动切回");
  await expect(
    dialog.getByRole("button", { name: "写入配置", exact: true }),
  ).toBeVisible();
  expect(await page.evaluate(() => window.modelServiceFixture.actions)).toEqual(
    ["verify:source-Alpha:a", "verify:source-Beta:b", "prepare-service"],
  );
  expect(
    await page.evaluate(() => window.modelServiceFixture.transactions[0].model),
  ).toBe("a");
});

test("blocks an unverified catalog member before preparing a connection", async ({
  page,
}) => {
  await page.goto("/tests/frontend/model-services.html?agent=opencode");
  await page.evaluate(() => {
    window.modelServiceFixture.failVerifyModels = ["b"];
  });
  await page
    .getByRole("combobox", { name: "OpenCode 模型连接", exact: true })
    .click();
  await page.getByRole("option", { name: "编程服务", exact: true }).click();
  const dialog = page.getByRole("dialog");
  await dialog.getByRole("button", { name: "验证并生成预览" }).click();
  await expect(dialog).toContainText("模型 b 验证失败，已保留原连接");
  await expect(
    dialog.getByRole("button", { name: "写入配置", exact: true }),
  ).toHaveCount(0);
  expect(
    await page.evaluate(() => window.modelServiceFixture.transactions),
  ).toEqual([]);
});

test("provides common presets and explicit token units for context window and max output", async ({
  page,
}) => {
  await page.goto("/tests/frontend/model-services.html");
  await openModelService(page);
  const memberDialog = await openMemberConfig(page, "Pro");
  const contextInput = memberDialog.getByRole("spinbutton", {
    name: "上下文窗口（Token）",
  });
  const outputInput = memberDialog.getByRole("spinbutton", {
    name: "最大输出（Token）",
  });
  const contextPresets = memberDialog.getByRole("group", {
    name: "常用上下文窗口预设",
  });
  const outputPresets = memberDialog.getByRole("group", {
    name: "常用最大输出预设",
  });

  await contextPresets
    .getByRole("button", { name: "128K", exact: true })
    .click();
  await expect(contextInput).toHaveValue("128000");
  await expect(memberDialog).toContainText("128K tokens（128,000 tokens）");

  await outputPresets.getByRole("button", { name: "16K", exact: true }).click();
  await expect(outputInput).toHaveValue("16384");
  await expect(memberDialog).toContainText("16K tokens（16,384 tokens）");

  // Switching to 32K context automatically disables >=32K output presets and clamps output.
  await outputPresets.getByRole("button", { name: "64K", exact: true }).click();
  await expect(outputInput).toHaveValue("65536");
  await contextPresets
    .getByRole("button", { name: "32K", exact: true })
    .click();
  await expect(contextInput).toHaveValue("32000");
  await expect(outputInput).toHaveValue("16384");
  await expect(
    outputPresets.getByRole("button", { name: "32K", exact: true }),
  ).toBeDisabled();
  await expect(
    outputPresets.getByRole("button", { name: "64K", exact: true }),
  ).toBeDisabled();
});
