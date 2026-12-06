import { expect, test, type Locator, type Page } from "@playwright/test";
import type {} from "./provider-model-inventory-harness";
import { openDirectoryModel } from "./fixtures/model-directory";

const modelTable = (page: Page) =>
  page.getByRole("region", { name: "模型目录", exact: true });

function fact(channel: Locator, label: string) {
  return channel.locator("dl > div").filter({ hasText: label }).locator("dd");
}

test("assigning a supplier resumes an existing preview without embedding history", async ({
  page,
}) => {
  await page.goto(
    "/tests/frontend/provider-model-inventory.html?mode=binding-preview#/providers/a?tab=models",
  );
  const assign = page.getByRole("button", {
    name: "分配给 Agent",
    exact: true,
  });
  await assign.click();
  await page.getByRole("button", { name: "OpenCode CLI", exact: true }).click();
  const pending = page.getByRole("dialog", {
    name: "重启 Agent 并生效",
    exact: true,
  });
  await expect(pending).toContainText("既有待应用目标");
  await expect(
    page.getByRole("region", { name: "配置切换与备份记录" }),
  ).toHaveCount(0);
  await pending
    .getByRole("button", { name: "撤销待应用", exact: true })
    .click();
  await expect(pending).toHaveCount(0);
  await expect(page.getByText("已撤销待应用切换")).toBeVisible();
  await assign.click();
  await page.getByRole("button", { name: "OpenCode CLI", exact: true }).click();
  const draft = page.getByRole("dialog", { name: /^切换 OpenCode.* 的模型$/ });
  await expect(draft).toBeVisible();
  await draft
    .getByRole("button", { name: "管理启用模型", exact: true })
    .click();
  await expect(draft).toHaveCount(0);
  await expect(page).toHaveURL(/#\/providers\/a\?tab=models$/);
});

test("IAM Client 登录、读取额度、处理远端失效和断开", async ({ page }) => {
  await page.goto("/tests/frontend/provider-model-inventory.html");
  await page.setViewportSize({ width: 720, height: 840 });
  await page.getByRole("tab", { name: "供应商连接" }).click();
  const form = page.getByRole("form", { name: "登录 IAM 网关" });
  const host = form.getByLabel("Host 地址");
  const username = form.getByLabel("成员登录名");
  const password = form.getByLabel("成员密码");
  const login = form.getByRole("button", { name: "登录网关" });
  await host.fill("https://gateway.fixture.test");
  await username.fill("fixture-member");
  await password.fill("wrong-fixture-password");
  await login.click();
  await expect(page.getByRole("alert")).toContainText("远端账号或密码不正确");
  await expect(password).toHaveValue("");
  await password.fill("fixture-password");
  await password.press("Enter");

  const catalog = page
    .getByRole("region", { name: "IAM 网关账号" })
    .getByRole("table");
  await expect(
    catalog.getByRole("row", { name: /远端文档助手/ }),
  ).toContainText("已用 12 / 500 Token · 可用 488");
  await expect(catalog.locator("time")).toHaveAttribute(
    "datetime",
    "2026-12-03T00:00:00+00:00",
  );
  await expect(form).toHaveCount(0);
  await page.setViewportSize({ width: 1280, height: 900 });
  const refresh = page.getByRole("button", { name: "刷新目录" });
  await page.evaluate(() => {
    window.providerModelsFixture.iamClient = {
      state: "unavailable",
      endpoint: "https://gateway.fixture.test",
      displayName: "验收成员",
    };
  });
  await refresh.click();
  await expect(
    page.getByText("暂时无法读取远端目录，请检查连接后刷新。"),
  ).toBeVisible();
  await expect(catalog).toHaveCount(0);
  await page.evaluate(() => {
    window.providerModelsFixture.iamClient = {
      state: "expired",
      endpoint: "https://gateway.fixture.test",
      username: "fixture-member",
    };
  });
  await refresh.click();
  await expect(page.getByText("远端会话已失效，请重新登录。")).toBeVisible();
  await expect(host).toHaveValue("https://gateway.fixture.test");
  await expect(username).toHaveValue("fixture-member");
  await expect(password).toHaveValue("");
  await password.fill("fixture-password");
  await login.click();
  await expect(catalog).toBeVisible();
  await page.getByRole("button", { name: "断开连接" }).click();
  await expect(form).toBeVisible();
  await expect(catalog).toHaveCount(0);
});

for (const change of ["database", "recovery"] as const) {
  test(`${change}: identical provider metadata cannot reuse the old catalog`, async ({
    page,
  }) => {
    await page.goto("/tests/frontend/provider-model-inventory.html");
    await page.getByRole("tab", { name: "模型目录", exact: true }).click();
    await page.getByRole("button", { name: "读取全部模型目录" }).click();
    await expect(
      page.getByRole("status").filter({ hasText: "显示" }),
    ).toContainText("64 / 64");
    await page.evaluate((kind) => {
      if (kind === "database")
        window.providerModelsFixture.changeStore(
          "6087597b-0625-42ea-8fd0-e51f6ad16d01",
        );
      else window.providerModelsFixture.recover();
    }, change);
    await expect(
      page.getByRole("status").filter({ hasText: "显示" }),
    ).toContainText("2 / 2");
    await page.getByRole("button", { name: "读取全部模型目录" }).click();
    await expect(
      page.getByRole("status").filter({ hasText: "显示" }),
    ).toContainText("64 / 64");
    expect(
      await page.evaluate(
        () => window.providerModelsFixture.catalogReads.length,
      ),
    ).toBe(4);
  });
  test(`${change}: a late first catalog cannot publish or continue the old batch`, async ({
    page,
  }) => {
    await page.goto(
      "/tests/frontend/provider-model-inventory.html?mode=source-hold",
    );
    await page.getByRole("tab", { name: "模型目录", exact: true }).click();
    await page.getByRole("button", { name: "读取全部模型目录" }).click();
    await expect
      .poll(() =>
        page.evaluate(() => !!window.providerModelsFixture.finishCatalog),
      )
      .toBe(true);
    await page.evaluate((kind) => {
      if (kind === "database")
        window.providerModelsFixture.changeStore(
          "6087597b-0625-42ea-8fd0-e51f6ad16d01",
        );
      else window.providerModelsFixture.recover();
      window.providerModelsFixture.finishCatalog?.();
    }, change);
    await expect(
      page.getByRole("button", { name: "读取全部模型目录" }),
    ).toBeEnabled();
    await expect(
      page.getByRole("status").filter({ hasText: "显示" }),
    ).toContainText("2 / 2");
    expect(
      await page.evaluate(
        () => window.providerModelsFixture.catalogReads.length,
      ),
    ).toBe(1);
  });
}
test("a fresh batch can finish after recovery while the old first reply is still pending", async ({
  page,
}) => {
  await page.goto(
    "/tests/frontend/provider-model-inventory.html?mode=source-hold",
  );
  await page.getByRole("tab", { name: "模型目录", exact: true }).click();
  const read = page.getByRole("button", { name: "读取全部模型目录" });
  await read.click();
  await expect
    .poll(() =>
      page.evaluate(() => !!window.providerModelsFixture.finishCatalog),
    )
    .toBe(true);
  await page.evaluate(() => window.providerModelsFixture.recover());
  await expect(read).toBeEnabled();
  await read.click();
  const count = page.getByRole("status").filter({ hasText: "显示" });
  await expect(count).toContainText("64 / 64");
  await page.evaluate(() => window.providerModelsFixture.finishCatalog?.());
  await expect(read).toBeEnabled();
  await expect(count).toContainText("64 / 64");
  expect(
    await page.evaluate(() => window.providerModelsFixture.catalogReads.length),
  ).toBe(3);
});
test("missing database identity keeps registered models and prevents catalog discovery", async ({
  page,
}) => {
  await page.goto(
    "/tests/frontend/provider-model-inventory.html?mode=source-missing",
  );
  await page.getByRole("tab", { name: "模型目录", exact: true }).click();
  await expect(
    page.getByRole("button", { name: "读取全部模型目录" }),
  ).toBeDisabled();
  await expect(
    page.getByText("模型目录来源尚未核对", { exact: true }),
  ).toBeVisible();
  await expect(
    page.getByRole("status").filter({ hasText: "显示" }),
  ).toContainText("2 / 2");
  expect(
    await page.evaluate(() => window.providerModelsFixture.catalogReads.length),
  ).toBe(0);
});
for (const phase of ["before", "after"] as const) {
  test(`backend changes ${phase} catalog read while the view snapshot stays unchanged`, async ({
    page,
  }) => {
    await page.goto(
      `/tests/frontend/provider-model-inventory.html?mode=source-mismatch-${phase}`,
    );
    await page.getByRole("tab", { name: "模型目录", exact: true }).click();
    await page.getByRole("button", { name: "读取全部模型目录" }).click();
    await expect(
      page.getByText(/草稿属于另一个本机数据库/).first(),
    ).toBeVisible();
    await expect(
      page.getByRole("status").filter({ hasText: "显示" }),
    ).toContainText("2 / 2");
    expect(
      await page.evaluate(
        () => window.providerModelsFixture.catalogReads.length,
      ),
    ).toBe(phase === "before" ? 0 : 1);
  });
}

test("flat model rows lead to an independent page with scoped evidence and focused actions", async ({
  page,
}) => {
  await page.goto("/tests/frontend/provider-model-inventory.html");
  const table = modelTable(page);
  const search = page.getByRole("textbox", { name: "搜索模型或供应商" });
  await expect(search).toBeInViewport();
  await expect(table.getByRole("columnheader")).toHaveText([
    "模型",
    "通道数",
    "已启用",
    "已停用",
    "目录可选",
    "验证通过",
    "操作",
  ]);
  const shared = table.getByRole("row").filter({
    has: page.getByRole("cell", { name: "shared", exact: true }),
  });
  await expect(shared).toHaveCount(1);
  await expect(shared.getByRole("cell")).toHaveText([
    "shared",
    "2",
    "2",
    "0",
    "0",
    "0",
    "详情",
  ]);
  await search.fill("shared");
  const detail = await openDirectoryModel(page, "shared");
  const a = detail.getByRole("region", { name: "连接 A", exact: true });
  const b = detail.getByRole("region", { name: "连接 B", exact: true });
  await expect(fact(a, "调用次数")).toHaveText("85");
  await expect(a).toContainText("1,000 · 部分");
  await expect(fact(b, "调用次数")).toHaveText("1");
  await expect(b).toContainText("0 USD · 实际");
  expect(
    await page.evaluate(() => window.providerModelsFixture.catalogReads),
  ).toHaveLength(0);

  await detail.getByRole("button", { name: "读取来源目录" }).click();
  await expect(a).toContainText("131,072 Token");
  await expect(a).toContainText("8,192 Token");
  await expect(a).toContainText("工具调用：支持");
  await expect(a).toContainText("图片输入：不支持");
  await expect(b).toContainText("200,000 Token");
  await expect(b).toContainText("输入上限");
  await expect(b).toContainText("工具调用：未知");

  await page.goBack();
  await expect(search).toHaveValue("shared");
  await page.getByRole("button", { name: "读取全部模型目录" }).click();
  await expect(
    page.getByRole("status").filter({ hasText: "显示" }),
  ).toContainText("1 / 64");
  await search.fill("remote-model-061");
  await expect(table.getByRole("cell")).toHaveText([
    "remote-model-061",
    "1",
    "0",
    "0",
    "1",
    "0",
    "详情",
  ]);
  await openDirectoryModel(page, "remote-model-061");
  await expect(a).toContainText("目录可选");
  await expect(fact(a, "调用次数")).toHaveText("0");
  await expect(a.getByRole("link", { name: "添加模型" })).toHaveAttribute(
    "href",
    "#/providers/a?tab=models&model=remote-model-061",
  );

  await page.goBack();
  await search.fill("disabled");
  await openDirectoryModel(page, "disabled");
  await expect(a).toContainText("已停用");
  await expect(a).toContainText("未报告");
  await expect(a.getByRole("link", { name: "启用模型" })).toHaveAttribute(
    "href",
    "#/providers/a?tab=models&model=disabled",
  );
  await page.goBack();
  await search.fill("no-such-model");
  await expect(page.getByText("没有匹配的模型", { exact: true })).toBeVisible();
});

test("catalog loading, per-provider denial and retry preserve other providers and last snapshots", async ({
  page,
}) => {
  await page.goto("/tests/frontend/provider-model-inventory.html?mode=loading");
  await page.getByRole("tab", { name: "模型目录", exact: true }).click();
  await page.getByRole("textbox", { name: "搜索模型或供应商" }).fill("shared");
  await openDirectoryModel(page, "shared");
  await page.getByRole("button", { name: "读取来源目录" }).click();
  await expect(
    page.getByText("读取中…", { exact: true }).first(),
  ).toBeVisible();
  await page.evaluate(() => window.providerModelsFixture.finishCatalog?.());
  await expect(page.getByText("131,072 Token")).toBeVisible();
  await page.evaluate(() => {
    window.providerModelsFixture.denied = true;
    window.providerModelsFixture.usageFailed = true;
  });
  await page.getByRole("button", { name: "读取来源目录" }).click();
  await expect(page.getByText(/模型目录鉴权被拒绝/)).toBeVisible();
  await expect(page.getByText("200,000 Token")).toBeVisible();
  await expect(page.getByText(/上次快照 ·/)).toBeVisible();
  await page.getByRole("button", { name: "刷新用量" }).click();
  await expect(page.getByText(/保留上次快照/).first()).toBeVisible();
  await page.evaluate(() => {
    window.providerModelsFixture.denied = false;
    window.providerModelsFixture.usageFailed = false;
  });
  await page.getByRole("button", { name: "读取来源目录" }).click();
  await expect(page.getByText(/模型目录鉴权被拒绝/)).toHaveCount(0);
  await page.getByRole("button", { name: "重试调用统计" }).click();
  await expect(page.getByText("调用统计未更新", { exact: true })).toHaveCount(
    0,
  );
});

test("source and provider filters retain unknown permission state and narrow layout owns horizontal scroll", async ({
  page,
}) => {
  await page.setViewportSize({ width: 720, height: 700 });
  await page.goto("/tests/frontend/provider-model-inventory.html");
  await page.getByRole("tab", { name: "供应商连接", exact: true }).focus();
  await page.keyboard.press("ArrowLeft");
  await page.keyboard.press("Enter");
  await expect(
    page.getByRole("tab", { name: "模型目录", exact: true }),
  ).toHaveAttribute("aria-selected", "true");
  await page.getByRole("button", { name: "读取全部模型目录" }).click();
  await page
    .getByRole("combobox", { name: "模型来源筛选", exact: true })
    .click();
  await page.getByRole("option", { name: "连接 B", exact: true }).click();
  await expect(
    page.getByRole("status").filter({ hasText: "显示" }),
  ).toContainText("1 / 64");
  await openDirectoryModel(page, "shared");
  await page
    .getByRole("combobox", { name: "供应商调用来源", exact: true })
    .click();
  await page.getByRole("option", { name: "原生模型响应", exact: true }).click();
  await expect(
    page.getByText("原生会话来源未接入", { exact: true }),
  ).toBeVisible();
  await expect(
    fact(
      page
        .getByRole("region", { name: "模型详情", exact: true })
        .getByRole("region", { name: "连接 B", exact: true }),
      "调用次数",
    ),
  ).toHaveText("未知");
  expect(
    await page.evaluate(
      () => document.documentElement.scrollWidth <= innerWidth,
    ),
  ).toBe(true);
});

test("partial coverage, older services and missing providers do not fabricate zero usage", async ({
  page,
}) => {
  for (const mode of ["partial", "legacy", "empty"]) {
    await page.goto(
      `/tests/frontend/provider-model-inventory.html?mode=${mode}`,
    );
    await page.getByRole("tab", { name: "模型目录", exact: true }).click();
    if (mode === "empty") {
      await expect(
        page.getByRole("heading", {
          name: "尚无已配置的模型渠道",
          exact: true,
        }),
      ).toBeVisible();
      continue;
    }
    if (mode === "legacy") {
      await openDirectoryModel(page, "shared");
      await expect(page.getByText(/尚未提供按连接划分/)).toBeVisible();
    } else {
      await page.getByRole("button", { name: "读取全部模型目录" }).click();
      await page
        .getByRole("textbox", { name: "搜索模型或供应商" })
        .fill("remote-model-061");
      await openDirectoryModel(page, "remote-model-061");
    }
    await expect(
      fact(
        page
          .getByRole("region", { name: "模型详情", exact: true })
          .getByRole("region", { name: "连接 A", exact: true }),
        "调用次数",
      ),
    ).toHaveText("未知");
  }
});

test("same-authority refresh preserves the committed model page while metadata and directories are rechecked", async ({
  page,
}) => {
  await page.goto("/tests/frontend/provider-model-inventory.html");
  await page.getByRole("tab", { name: "模型目录", exact: true }).click();
  const read = page.getByRole("button", { name: "读取全部模型目录" });
  await read.click();
  await expect(
    page.getByRole("status").filter({ hasText: "显示" }),
  ).toContainText("64 / 64");
  await page.getByRole("button", { name: "下一页", exact: true }).click();
  const first = page
    .getByRole("region", { name: "模型目录", exact: true })
    .getByRole("row")
    .nth(1);
  const firstModel = first.getByRole("cell").first();
  const before = await firstModel.textContent();
  await read.click();
  await expect(read).toBeEnabled();
  await expect(firstModel).toHaveText(before!);
  await expect(
    page.getByRole("button", { name: "下一页", exact: true }),
  ).toBeDisabled();
});
