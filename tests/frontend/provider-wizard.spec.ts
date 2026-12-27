import { expect, test } from "@playwright/test";
import type {} from "./provider-auto-connect-harness";

test("guided provider onboarding reads models on one screen, optionally probes, and supports custom scope", async ({
  page,
}) => {
  await page.goto("/tests/frontend/provider-auto-connect.html?guided");
  const wizard = page.getByRole("region", { name: "添加模型供应商" });
  await expect(
    wizard.getByRole("button", { name: "保存供应商" }),
  ).toBeDisabled();
  await wizard.getByRole("combobox", { name: "供应商", exact: true }).click();
  await page.getByRole("option", { name: "DeepSeek", exact: true }).click();
  await wizard.getByRole("button", { name: "高级设置", exact: true }).click();
  await expect(
    wizard.getByRole("combobox", { name: "接口协议" }),
  ).toBeVisible();
  await wizard
    .getByRole("textbox", { name: "API Key", exact: true })
    .fill("fixture-key");

  await wizard.getByRole("button", { name: "获取模型", exact: true }).click();
  await expect(wizard.getByRole("combobox", { name: "默认模型" })).toHaveValue(
    /Fixture Chat/,
  );

  await wizard.getByRole("button", { name: "测试连接", exact: true }).click();
  await expect(wizard.getByText("连接已验证")).toBeVisible();
  expect(
    await page.evaluate(() => ({
      models: window.autoConnectFixture.draftProbes.map((item) => item.model),
      saved: window.autoConnectFixture.saved,
      reads: window.autoConnectFixture.modelRequests.length,
    })),
  ).toEqual({ models: ["fixture-chat"], saved: 0, reads: 1 });

  await wizard.getByRole("combobox", { name: "默认模型" }).click();
  await page.getByRole("option", { name: /Fixture Reasoner/ }).click();
  await wizard.getByText("自定义启用范围与补充模型", { exact: true }).click();
  const chat = wizard.getByRole("checkbox", { name: "加入 fixture-chat" });
  await expect(chat).toBeChecked();
  await expect(
    wizard.getByRole("checkbox", { name: "加入 fixture-reasoner" }),
  ).toBeChecked();
  await chat.uncheck();
  await wizard
    .getByRole("textbox", { name: "补充模型目录" })
    .fill("extra-model, another-model");
  await expect(
    wizard.getByRole("checkbox", { name: "同时生成同名默认模型服务" }),
  ).toHaveCount(0);
  await wizard.getByRole("button", { name: "保存供应商" }).click();
  await expect(wizard).toHaveCount(0);
  const result = await page.evaluate(() => ({
    provider: window.autoConnectFixture.manualSaves[0],
    createService: window.autoConnectFixture.makeDefaultService,
    credentialWrites: window.autoConnectFixture.credentials.length,
  }));
  expect(result.provider.model).toBe("fixture-reasoner");
  expect(result.provider.models).toEqual(
    expect.arrayContaining([
      "fixture-reasoner",
      "extra-model",
      "another-model",
    ]),
  );
  expect(result.provider.models).not.toContain("fixture-chat");
  expect(result.createService).toBe(false);
  expect(result.credentialWrites).toBe(1);
});

test("a LAN Ollama provider reads and saves its models without an API key", async ({
  page,
}) => {
  const endpoint = "http://192.168.50.10:11434/v1";
  await page.goto("/tests/frontend/provider-auto-connect.html?guided");
  const wizard = page.getByRole("region", { name: "添加模型供应商" });
  await wizard.getByRole("combobox", { name: "供应商", exact: true }).click();
  await page.getByRole("option", { name: "Ollama", exact: true }).click();
  await wizard.getByRole("button", { name: "高级设置", exact: true }).click();
  await wizard
    .getByRole("textbox", { name: "服务地址", exact: true })
    .fill(endpoint);
  await expect(wizard.getByRole("textbox", { name: "API Key" })).toHaveValue(
    "",
  );
  const fetchButton = wizard.getByRole("button", {
    name: "获取模型",
    exact: true,
  });
  await expect(fetchButton).toBeEnabled();
  await fetchButton.click();
  await expect(wizard.getByRole("combobox", { name: "默认模型" })).toHaveValue(
    /Fixture Chat/,
  );
  await wizard.getByRole("button", { name: "保存供应商" }).click();
  await expect(wizard).toHaveCount(0);
  const result = await page.evaluate(() => ({
    requests: window.autoConnectFixture.modelRequests,
    provider: window.autoConnectFixture.manualSaves[0],
    credentialWrites: window.autoConnectFixture.credentials.length,
  }));
  expect(result.requests).toEqual([
    { endpoint, protocol: "responses", vendor: "ollama", credentialRef: null },
  ]);
  expect(result.provider).toMatchObject({
    endpoint,
    vendor: "ollama",
    model: "fixture-chat",
    credentialRef: null,
    modelCatalog: { sourceUrl: `${endpoint}/models`, credentialRef: null },
  });
  expect(result.credentialWrites).toBe(0);
});

test("empty directory offers a manual default and a save without publishing a model service", async ({
  page,
}) => {
  await page.goto(
    "/tests/frontend/provider-auto-connect.html?guided&mode=models-empty",
  );
  const wizard = page.getByRole("region", { name: "添加模型供应商" });
  await wizard.getByRole("combobox", { name: "供应商", exact: true }).click();
  await page.getByRole("option", { name: "DeepSeek", exact: true }).click();
  await wizard
    .getByRole("textbox", { name: "API Key", exact: true })
    .fill("fixture-key");
  await wizard.getByRole("button", { name: "获取模型", exact: true }).click();
  await expect(wizard.getByText(/服务商返回空目录/)).toBeVisible();
  await wizard.getByRole("button", { name: "手动输入模型 ID" }).click();
  await wizard.getByRole("textbox", { name: "默认模型" }).fill("custom-model");
  await wizard.getByRole("button", { name: "保存供应商" }).click();
  await expect(wizard).toHaveCount(0);
  expect(
    await page.evaluate(() => ({
      model: window.autoConnectFixture.manualSaves[0].model,
      createService: window.autoConnectFixture.makeDefaultService,
      probes: window.autoConnectFixture.draftProbes.length,
    })),
  ).toEqual({ model: "custom-model", createService: false, probes: 0 });
});
