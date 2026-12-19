import { test, expect, type Page } from "@playwright/test";
import type {} from "./settings-api-harness";
const request = {
  storeId: "00000000-0000-4000-8000-000000000001",
  operationId: "1cece095-c5a6-4dfc-8cf7-f14099531504",
  expectedRevision: 0,
  value: { captureContent: false, retentionDays: 7 as const },
};
for (const action of ["清理并关闭", "重建索引"]) {
  test(`native storage invalidates ${action} after a settings change`, async ({
    page,
  }) => {
    await page.clock.install();
    await page.goto("/tests/frontend/settings-api.html?mode=storage");
    await page.getByRole("button", { name: action }).click();
    const dialog = page.getByRole("dialog");
    const confirm = dialog.getByRole("button", { name: "确认" });
    await expect(confirm).toBeEnabled();
    await page.clock.fastForward(16000);
    await expect(page.getByText("/fixture/changed")).toBeAttached();
    await expect(confirm).toBeDisabled();
    await expect(dialog.getByRole("alert")).toContainText("重新确认");
    await dialog.getByRole("button", { name: "取消" }).click();
    await page.getByRole("button", { name: action }).click();
    await expect(confirm).toBeEnabled();
    expect(await page.evaluate(() => window.settingsScopedCommands)).toEqual(
      [],
    );
  });
}

test("native storage resets a draft password when changing the destination database", async ({
  page,
}) => {
  await page.goto("/tests/frontend/settings-api.html?mode=storage");
  const password = page.getByLabel("密码", { exact: true });
  await password.fill("synthetic");
  await page.getByLabel("数据库", { exact: true }).fill("two");
  await expect(password).toHaveValue("");
  await page.getByRole("button", { name: "保存设置" }).click();
  await expect(page.getByRole("dialog")).toContainText("two");
});

async function save(page: Page, value = request) {
  return page.evaluate(async (input) => {
    try {
      await window.settingsScopedClient.saveSettings(input);
      return "saved";
    } catch (e) {
      return e && typeof e === "object" && "code" in e
        ? String(e.code)
        : String(e);
    }
  }, value);
}
test("route archive accepts protected overflow only up to the lease cap", async ({
  page,
}) => {
  for (const leases of [4097, 16_384, 16_385]) {
    await page.goto(`/tests/frontend/settings-api.html?leases=${leases}`);
    const preview = page.evaluate(
      (storeId) =>
        window.settingsScopedClient.archiveRouteSessions({ storeId }),
      request.storeId,
    );
    if (leases <= 16_384) expect((await preview).leases).toBe(leases);
    else await expect(preview).rejects.toThrow("无法核对路由归档结果");
  }
});
for (const [mode, code] of [
  ["unsupported", "settings_protocol_unavailable"],
  ["wrong-store", "operation_store_changed"],
]) {
  test(`${mode} preflight never transmits a settings mutation`, async ({
    page,
  }) => {
    await page.goto(`/tests/frontend/settings-api.html?mode=${mode}`);
    expect(await save(page)).toBe(code);
    expect(
      await page.evaluate(() =>
        window.settingsScopedCommands.map((x) => x.name),
      ),
    ).toEqual(["get_scoped_settings_operation"]);
  });
}
test("a supported missing operation sends the original scope and an existing receipt does not skip backend conflict checks", async ({
  page,
}) => {
  for (const mode of ["missing", "existing", "conflict"]) {
    await page.goto(`/tests/frontend/settings-api.html?mode=${mode}`);
    expect(await save(page)).toBe(
      mode === "conflict" ? "operation_conflict" : "saved",
    );
    const commands = await page.evaluate(() => window.settingsScopedCommands);
    expect(commands.map((x) => x.name)).toEqual([
      "get_scoped_settings_operation",
      "save_settings",
    ]);
    expect(commands[0].args).toEqual({
      storeId: request.storeId,
      operationId: request.operationId,
    });
    expect(commands[1].args).toEqual({ settings: request });
  }
});
test("request mutation during preflight cannot redirect the pending save", async ({
  page,
}) => {
  await page.goto("/tests/frontend/settings-api.html?mode=held");
  await page.evaluate((input) => {
    window.mutableSettingsRequest = input;
    window.pendingSettingsSave =
      window.settingsScopedClient.saveSettings(input);
  }, request);
  await expect
    .poll(() => page.evaluate(() => window.settingsScopedCommands.length))
    .toBe(1);
  await page.evaluate(() => {
    window.mutableSettingsRequest!.storeId =
      "00000000-0000-4000-8000-000000000002";
    window.mutableSettingsRequest!.value.retentionDays = 90;
    window.releaseSettingsProbe();
  });
  await page.evaluate(() => window.pendingSettingsSave);
  expect(
    (await page.evaluate(() => window.settingsScopedCommands))[1].args,
  ).toEqual({ settings: request });
});
test("invalid request identity invokes nothing and a wrong-scope receipt remains unknown", async ({
  page,
}) => {
  await page.goto("/tests/frontend/settings-api.html?mode=malformed");
  expect(await save(page, { ...request, storeId: "invalid" })).toBe(
    "invalid_input",
  );
  expect(await page.evaluate(() => window.settingsScopedCommands.length)).toBe(
    0,
  );
  expect(await save(page)).toBe("transport_invalid_response");
});

test("the API distinguishes a preflight failure from an uncertain mutation response", async ({
  page,
}) => {
  for (const mode of ["probe-timeout", "malformed"]) {
    await page.goto(`/tests/frontend/settings-api.html?mode=${mode}`);
    const result = await page.evaluate(async (input) => {
      try {
        await window.settingsScopedClient.saveSettings(input);
        return null;
      } catch (e) {
        const error = e as { phase?: string; outcomeUnknown: boolean };
        return {
          phase: error.phase ?? null,
          outcomeUnknown: error.outcomeUnknown,
        };
      }
    }, request);
    expect(result).toEqual(
      mode === "probe-timeout"
        ? { phase: "preflight", outcomeUnknown: false }
        : { phase: null, outcomeUnknown: true },
    );
    expect(
      await page.evaluate(() => window.settingsScopedCommands.length),
    ).toBe(mode === "probe-timeout" ? 1 : 2);
  }
});
