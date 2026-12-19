import { test, expect, type Page } from "@playwright/test";

async function openMaintenance(page: Page, flags = "") {
  await page.goto("/tests/frontend/agent-versions.html?updates&" + flags);
  await page.getByRole("button", { name: "版本管理" }).click();
  const dialog = page.getByRole("dialog");
  await dialog.getByRole("button", { name: "更新与回滚" }).click();
  return dialog;
}
const events = (page: Page) =>
  page.evaluate(() => Reflect.get(window, "versionEvents"));

for (const [agent, version, note] of [
  ["codex", "0.177.4", "安装校验不会启动 Codex"],
  ["dsh", "0.3.0-rc.1", "不启用桥接插件"],
  ["antigravity", "1.5.30", "安装不会授予查询权限"],
]) {
  test(agent + " 单独安装、复核并定位受管版本", async ({ page }) => {
    await page.goto(
      "/tests/frontend/agent-versions.html?updates&agent=" + agent,
    );
    await page.getByRole("button", { name: "版本管理" }).click();
    const dialog = page.getByRole("dialog");
    await dialog.getByRole("button", { name: "安装与升级" }).click();
    await expect(dialog.getByLabel("指定版本")).toHaveCount(
      agent === "codex" ? 1 : 0,
    );
    await expect(dialog).not.toContainText("任务首选");
    await dialog.getByRole("button", { name: "在线查新" }).click();
    const button = dialog.getByRole("button", { name: "预览安装 " + version });
    await button.click();
    await expect(dialog.getByLabel("版本变更预览")).toContainText(note);
    expect(await events(page)).toEqual(["check", "preview:" + version]);
    await dialog.getByRole("button", { name: "确认指定版本安装" }).click();
    await expect(dialog).toContainText("Worksha 受管 " + version);
    await expect(
      dialog.getByRole("button", { name: "预览 " + version }),
    ).toBeDisabled();
    await dialog.getByRole("button", { name: "在访达中显示" }).click();
    expect(await events(page)).toEqual([
      "check",
      "preview:" + version,
      "apply",
      "reveal:" +
        agent +
        ":" +
        (agent === "dsh" ? "managedDesktop" : "managed"),
    ]);
    expect(
      await page.evaluate(() => Reflect.get(window, "nativeCalls")),
    ).toEqual([]);
  });
}

test("分开核对两条发行线，确认前不写入，完成后复核任务首选", async ({
  page,
}) => {
  const dialog = await openMaintenance(page);
  expect(await events(page)).toEqual([]);
  await dialog.getByRole("button", { name: "在线查新" }).click();
  await expect(
    dialog.getByRole("button", { name: "预览 1.19.6" }),
  ).toBeVisible();
  await dialog.getByRole("button", { name: "预览 2.5.1" }).click();
  await expect(dialog.getByLabel("版本变更预览")).toContainText(
    "请核对项目兼容性",
  );
  await expect(dialog.getByLabel("版本变更预览")).toContainText(
    "sha512-fixture",
  );
  expect(await events(page)).toEqual(["check", "preview:2.5.1"]);
  await dialog.getByRole("button", { name: "确认跨主版本升级" }).click();
  await expect(dialog.getByText("已复核并保存")).toBeVisible();
  await expect(dialog).toContainText("任务首选 · Worksha 受管 2.5.1");
  expect(await events(page)).toEqual(["check", "preview:2.5.1", "apply"]);
});

test("查新失败保留过期结果，离线回滚仍需确认", async ({ page }) => {
  const dialog = await openMaintenance(page, "offline");
  await dialog.getByRole("button", { name: "在线查新" }).click();
  await expect(dialog.getByText("已过期")).toHaveCount(2);
  await expect(dialog.getByRole("button", { name: /预览 1.19/ })).toHaveCount(
    0,
  );
  await dialog.getByRole("button", { name: /回滚至/ }).click();
  await dialog.getByRole("button", { name: "取消预览" }).click();
  expect(await events(page)).toEqual(["check", "preview:rollback"]);
  await dialog.getByRole("button", { name: /回滚至/ }).click();
  await dialog.getByRole("button", { name: "确认回滚" }).click();
  await expect(dialog).toContainText("任务首选 · Worksha 受管 1.16.1");
});

test("指定版本后可取消下载，保留原任务首选", async ({ page }) => {
  const dialog = await openMaintenance(page, "slow");
  await dialog.getByLabel("指定版本").fill("1.16.1");
  await dialog.getByRole("button", { name: "预览安装或切换" }).click();
  await dialog.getByRole("button", { name: "确认降级" }).click();
  await dialog.getByRole("button", { name: "取消操作" }).click();
  await expect(dialog.getByText("操作已取消")).toBeVisible();
  expect(await events(page)).toEqual(["preview:1.16.1", "apply", "cancel"]);
  await expect(dialog).toContainText("任务首选 · 本机安装 1.18.13");
});

test("预览过期不会自动重放", async ({ page }) => {
  const dialog = await openMaintenance(page, "expired");
  await dialog.getByRole("button", { name: /回滚至/ }).click();
  await dialog.getByRole("button", { name: "确认回滚" }).click();
  await expect(dialog.getByRole("alert")).toContainText("预览已过期");
  expect(await events(page)).toEqual(["preview:rollback", "apply"]);
  await expect(dialog.getByRole("button", { name: "确认回滚" })).toHaveCount(0);
});

test("多安装清单保留父应用、独立 CLI 和首选版本，支持恢复", async ({
  page,
}) => {
  await page.goto("/tests/frontend/agent-versions.html?missing");
  await page.getByRole("button", { name: "版本管理" }).click();
  const dialog = page.getByRole("dialog");
  await expect(dialog.getByText("首选版本已失效")).toBeVisible();
  await expect(dialog.getByText("2.4.5", { exact: true })).toHaveCount(2);
  await expect(dialog.getByRole("button", { name: "设为首选" })).toHaveCount(2);
  const bundled = dialog.getByRole("row").filter({ hasText: "内嵌 CLI" });
  await bundled.getByRole("button", { name: "设为首选" }).click();
  await expect(bundled.getByText("已选用")).toBeVisible();
  await expect(dialog.getByText("首选版本已失效")).toHaveCount(0);
  await bundled.getByRole("button", { name: "恢复自动" }).click();
  await expect(dialog.getByText("自动选择")).toBeVisible();
});
test("目标变更后保留上次结果并要求重新检查", async ({ page }) => {
  await page.goto("/tests/frontend/agent-versions.html?stale");
  await page.getByRole("button", { name: "版本管理" }).click();
  const dialog = page.getByRole("dialog");
  await dialog.getByRole("button", { name: "设为首选" }).first().click();
  await expect(dialog.getByRole("alert")).toContainText("目标已变化");
  await expect(
    dialog.getByRole("button", { name: "设为首选" }).first(),
  ).toBeDisabled();
  await dialog.getByRole("button", { name: "重新检测" }).click();
  await expect(
    dialog.getByRole("button", { name: "设为首选" }).first(),
  ).toBeEnabled();
});
test("仅随附包可申请原生历史，未点击前不会读取", async ({ page }) => {
  await page.goto("/tests/frontend/agent-versions.html");
  const calls = () => page.evaluate(() => Reflect.get(window, "nativeCalls"));
  const buttons = page.getByRole("button", { name: "授权并同步原生历史" });
  await expect(buttons).toHaveCount(2);
  expect(await calls()).toEqual([]);
  await buttons.first().click();
  await buttons.last().click();
  expect((await calls()).sort()).toEqual([
    "net.worksha.antigravity.source",
    "net.worksha.dsh-desktop",
  ]);
  await page.goto("/tests/frontend/agent-versions.html?foreign");
  await expect(page.getByRole("button", { name: "版本管理" })).toBeVisible();
  await expect(buttons).toHaveCount(0);
});
