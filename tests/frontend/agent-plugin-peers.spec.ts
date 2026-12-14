import { expect, test } from "@playwright/test";

for (const scenario of ["paired", "separate"]) {
  test(`客户端档案按同一家族快照显示产品和共享用量 ${scenario}`, async ({
    page,
  }) => {
    await page.goto(
      `/tests/frontend/tables.html?mode=activity&profileUsage=${scenario}#/agents`,
    );
    await page
      .getByLabel("Agent 列表", { exact: true })
      .getByRole("row")
      .filter({ hasText: "Codex 桌面端" })
      .press("Enter");
    const inspector = page.getByLabel("Agent 详情检视器", { exact: true });
    const value = (label: string) =>
      inspector
        .getByRole("listitem")
        .filter({ hasText: label })
        .locator('[data-slot="detail-list-value"]');
    await expect(value("本端已确认")).toHaveText("1 次 · 12 tok");
    await expect(value("同家族未区分端")).toHaveText(
      scenario === "paired" ? "0 次" : "1 次 · 20 tok",
    );
    await expect(value("家族合计")).toHaveText(
      scenario === "paired" ? "1 次 · 12 tok" : "2 次 · 32 tok",
    );
    const distribution = inspector.getByLabel("模型调用分布", { exact: true });
    await expect(
      distribution.getByText("fixture-gateway-model", { exact: true }),
    ).toHaveCount(1);
    await expect(
      distribution.getByText("fixture-shared-model", { exact: true }),
    ).toHaveCount(scenario === "paired" ? 0 : 1);
  });
}

test("上传来源与系统 Agent 共用列表，详情只展示已声明能力", async ({
  page,
}) => {
  await page.goto(
    "/tests/frontend/tables.html?mode=agents&uploadedAgent&genericAgent#/agents",
  );
  const table = page
    .getByLabel("Agent 列表", { exact: true })
    .getByRole("table");
  for (const name of [
    "Codex CLI",
    "Claude Code CLI",
    "OpenCode CLI",
    "OpenCode Desktop",
    "DeepSeek Harness 桌面端",
    "Hermes Agent",
    "Example Agent",
  ])
    await expect(table.getByRole("row").filter({ hasText: name })).toHaveCount(
      1,
    );
  const row = table.getByRole("row").filter({ hasText: "Example Agent" });
  await expect(row).toContainText("尚未授权读取");
  await expect(row).toContainText("仅观测");
  await row.getByRole("link", { name: "详情 Example Agent" }).click();
  const tabs = page.getByRole("tablist", { name: "Agent 详情" });
  await expect(tabs.getByRole("tab")).toHaveCount(3);
  await expect(tabs.getByRole("tab", { name: "概览" })).toHaveAttribute(
    "aria-selected",
    "true",
  );
  await expect(tabs.getByRole("tab", { name: "Sessions" })).toBeVisible();
  await tabs.getByRole("tab", { name: "连接与观测" }).click();
  await expect(
    page.getByRole("link", { name: "管理来源插件" }),
  ).toHaveAttribute("href", "#/plugins?scene=agents");
});

test("Agent 接入场景同时展示系统自带与用户上传的接入", async ({ page }) => {
  await page.goto("/tests/frontend/plugin-center.html?mode=agent-peers");
  await page.getByRole("button", { name: "Agent 接入", exact: true }).click();
  const table = page
    .getByLabel("插件中心列表", { exact: true })
    .getByRole("table");
  for (const name of [
    "Claude 接入",
    "Codex 接入",
    "OpenCode 共享会话",
    "OpenCode CLI",
    "OpenCode Desktop",
    "DeepSeek Harness 桌面端",
    "Hermes Agent",
  ]) {
    const row = table.getByRole("row").filter({ hasText: name });
    await expect(row).toContainText("系统自带");
    await expect(row.getByRole("switch")).toHaveCount(1);
  }
  await expect(
    table.getByRole("row").filter({ hasText: "Aurora 只读会话" }),
  ).toContainText("用户上传");
});

test("DeepSeek Harness 无会话来源时仍可从列表验证 Provider、预览、应用和恢复", async ({
  page,
}) => {
  const name = "DeepSeek Harness 桌面端";
  await page.goto(
    "/tests/frontend/tables.html?mode=agents&uploadedAgent&connectionAdapter&cleanDsh#/agents",
  );
  const current = page.getByLabel(`${name} 当前连接`);
  const picker = page.getByRole("combobox", { name: `${name} 模型连接` });
  const dialog = page.getByRole("dialog");
  await expect(current).toHaveText("切换时授权");
  await picker.click();
  await expect(
    page.getByRole("group", { name: "Provider", exact: true }),
  ).toBeVisible();
  await expect(
    page.getByRole("group", { name: "模型服务", exact: true }),
  ).toBeVisible();
  await page.getByRole("option", { name: "连接 000" }).click();
  await expect(
    dialog.getByRole("button", { name: "授权、验证并预览" }),
  ).toBeDisabled();
  const model = dialog.getByRole("combobox", { name: "选择模型" });
  await model.fill("model-042");
  await page.getByRole("option", { name: "model-042", exact: true }).click();
  await dialog.getByRole("button", { name: "授权、验证并预览" }).click();
  await expect(dialog).toContainText("新会话");
  await expect(dialog).toContainText("model-042");
  await expect(current).toHaveText("dsh · native");
  await dialog.getByRole("button", { name: "确认切换默认模型" }).click();
  await expect(current).toHaveText("Provider · 连接 000 · model-042");

  await page.getByRole("link", { name: `详情 ${name}` }).click();
  await expect(page.getByRole("tab", { name: "Sessions" })).toBeVisible();
  await page
    .getByRole("button", { name: "← 本机 Agents", exact: true })
    .click();
  await expect(current).toHaveText("Provider · 连接 000 · model-042");
  await page.getByRole("button", { name: "恢复变更前的连接" }).click();
  await dialog.getByRole("button", { name: "确认恢复" }).click();
  await expect(current).toHaveText("dsh · native");
  await expect(
    page.getByRole("button", { name: "恢复变更前的连接" }),
  ).toHaveCount(0);
});

test("声明模型连接能力的新 Agent 复用列表入口和模型服务恢复", async ({
  page,
}) => {
  await page.goto(
    "/tests/frontend/tables.html?mode=agents&uploadedAgent&connectionAdapter&genericAgent#/agents",
  );
  const current = page.getByRole("status", { name: "Example Agent 当前连接" });
  const dialog = page.getByRole("dialog");
  await page.getByRole("combobox", { name: "Example Agent 模型连接" }).click();
  await page.getByRole("option", { name: "Fixture model service" }).click();
  await expect(dialog.getByRole("combobox", { name: "选择模型" })).toHaveCount(
    0,
  );
  await dialog.getByRole("button", { name: "取消" }).click();
  await expect(current).toHaveText("切换时授权");

  await page.getByRole("combobox", { name: "Example Agent 模型连接" }).click();
  await page.getByRole("option", { name: "Fixture model service" }).click();
  await dialog.getByRole("button", { name: "授权、验证并预览" }).click();
  await dialog.getByRole("button", { name: "确认切换默认模型" }).click();
  await expect(current).toHaveText(
    "模型服务 · Fixture model service · Fixture default model",
  );
  await page.getByRole("button", { name: "恢复变更前的连接" }).click();
  await dialog.getByRole("button", { name: "确认恢复" }).click();
  await expect(current).toHaveText("dsh · native");
});

test("Antigravity 的本机入口只展示 App 和 CLI，保留历史 IDE 详情链接", async ({
  page,
}) => {
  await page.goto(
    "/tests/frontend/tables.html?mode=agents&antigravity#/agents",
  );
  const table = page.getByLabel("Agent 列表", { exact: true });
  await expect(
    table.getByRole("row").filter({ hasText: "Antigravity App" }),
  ).toHaveCount(1);
  await expect(
    table.getByRole("row").filter({ hasText: "Antigravity CLI" }),
  ).toHaveCount(1);
  await expect(
    table.getByRole("row").filter({ hasText: "Antigravity IDE" }),
  ).toHaveCount(0);
  await page.goto(
    "/tests/frontend/tables.html?mode=agents&antigravity#/agents/net.worksha.antigravity.source%3Aide",
  );
  await expect(
    page.getByRole("heading", { name: "Antigravity IDE", exact: true }),
  ).toBeVisible();
});

test("调用日志只提供有读取权限的双端模型筛选，切换工具和网关时清除", async ({
  page,
}) => {
  const path = "/tests/frontend/tables.html?mode=workspace&antigravity";
  await page.goto(path + "#/requests");
  const picker = page.getByRole("combobox", { name: "调用日志 Agent" });
  const client = (name: string) =>
    page.getByRole("option", { name: "Antigravity " + name, exact: true });
  await picker.click();
  await expect(client("App")).toBeVisible();
  await expect(client("IDE")).toHaveCount(0);
  await client("CLI").click();
  await expect(picker).toContainText("Antigravity CLI");
  await expect(page).toHaveURL(/agent=net.worksha.antigravity.source%3Acli/);
  await page.getByRole("tab", { name: "MCP", exact: true }).click();
  await expect(picker).toContainText("全部 Agents");
  await picker.click();
  await expect(client("CLI")).toHaveCount(0);
  await page.keyboard.press("Escape");
  await page.getByRole("tab", { name: "模型", exact: true }).click();
  await picker.click();
  await client("App").click();
  await page.getByRole("combobox", { name: "调用来源" }).click();
  await page.getByRole("option", { name: "网关", exact: true }).click();
  await expect(picker).toContainText("全部 Agents");
  await picker.click();
  await expect(client("App")).toHaveCount(0);
  await page.goto(path + "&revoked#/requests");
  await picker.click();
  await expect(client("App")).toHaveCount(0);
  await expect(client("CLI")).toHaveCount(0);
});

test("模型详情可把所选模型接入 DeepSeek Harness 并回读当前连接", async ({
  page,
}) => {
  const name = "DeepSeek Harness 桌面端";
  const modelDetail = "#/providers/_model%3Amodel-000";
  await page.goto(
    `/tests/frontend/tables.html?mode=agents&uploadedAgent&connectionAdapter&cleanDsh&connectFromModel${modelDetail}`,
  );
  await page.getByRole("button", { name: "用于 Agent" }).click();
  await page.getByRole("link", { name, exact: true }).click();
  await page.getByRole("button", { name: "配置所选模型" }).click();
  const dialog = page.getByRole("dialog");
  await expect(dialog).toContainText("授权保存在此设备");
  await expect(dialog.getByRole("combobox", { name: "选择模型" })).toHaveValue(
    "model-000",
  );
  await dialog.getByRole("button", { name: "授权、验证并预览" }).click();
  await dialog.getByRole("button", { name: "确认切换默认模型" }).click();
  await expect(
    page.getByRole("status", { name: `${name} 当前连接` }),
  ).toHaveText("Provider · 连接 000 · model-000");
  await page.evaluate((hash) => {
    location.hash = hash;
  }, modelDetail);
  await expect(page.getByText(`已接入 ${name}`)).toBeVisible();
});

test("DeepSeek Harness 官方账号从同一选择器读取登录状态、切换并恢复默认模型", async ({
  page,
}) => {
  const name = "DeepSeek Harness 桌面端";
  await page.goto(
    "/tests/frontend/tables.html?mode=agents&uploadedAgent&connectionAdapter&cleanDsh#/agents",
  );
  const dialog = page.getByRole("dialog");
  await page.getByRole("combobox", { name: `${name} 模型连接` }).click();
  await page.getByRole("option", { name: "DeepSeek 官方账号" }).click();
  await dialog.getByRole("button", { name: "授权并读取模型" }).click();
  await expect(
    dialog.getByText(/请先在 DeepSeek Harness 登录官方账号/),
  ).toBeVisible();
  await dialog.getByRole("button", { name: "读取账号模型" }).click();
  await dialog.getByRole("combobox", { name: "选择模型" }).fill("DeepSeek");
  await page.getByRole("option", { name: "DeepSeek Fixture" }).click();
  await dialog.getByRole("button", { name: "生成预览" }).click();
  await expect(dialog).toContainText("DeepSeek Fixture");
  await dialog.getByRole("button", { name: "确认切换默认模型" }).click();
  const current = page.getByRole("status", { name: `${name} 当前连接` });
  await expect(current).toHaveText("DeepSeek 官方账号 · deepseek-fixture");
  await page.getByRole("button", { name: "恢复变更前的连接" }).click();
  await dialog.getByRole("button", { name: "确认恢复" }).click();
  await expect(current).toHaveText("dsh · native");
});
