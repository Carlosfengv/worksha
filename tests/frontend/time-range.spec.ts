import { expect, test, type Page } from "@playwright/test";

const start = "2026-10-18T23:15:00.000Z";
const end = "2026-10-20T02:35:00.000Z";
const period = start + "/" + end;

async function openRange(page: Page, name: string) {
  await page.getByRole("combobox", { name, exact: true }).click();
  await page.getByRole("option", { name: /自定义时间/ }).click();
  await expect(page.getByLabel("开始时间", { exact: true })).toBeVisible();
}

async function choosePeriod(page: Page) {
  await page.getByLabel("开始时间", { exact: true }).fill("2026-10-19T07:15");
  await page.getByLabel("结束时间", { exact: true }).fill("2026-10-20T10:35");
  await page.getByRole("button", { name: "应用", exact: true }).click();
  await expect(page.getByText("自定义时间范围", { exact: true })).toHaveCount(
    0,
  );
}

test("overview keeps a fixed Shanghai interval during refresh and can switch back to 3d", async ({
  page,
}) => {
  await page.setViewportSize({ width: 1080, height: 720 });
  await page.goto("/tests/frontend/tables.html?mode=activity#/overview");
  const custom = page.getByRole("button", { name: "自定义统计时间范围" });
  await custom.click();
  await page.getByLabel("开始时间", { exact: true }).fill("2026-10-20T10:35");
  await page.getByLabel("结束时间", { exact: true }).fill("2026-10-20T10:35");
  await expect(
    page.getByRole("button", { name: "应用", exact: true }),
  ).toBeDisabled();
  await expect(
    page.getByRole("alert").filter({ hasText: "结束时间须晚于开始时间" }),
  ).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(
    page.getByRole("tab", { name: "24h", exact: true }),
  ).toHaveAttribute("aria-selected", "true");
  await custom.click();
  await choosePeriod(page);
  await expect(custom).toContainText("07:15");
  await expect
    .poll(() => page.evaluate(() => window.overviewReads.at(-1)))
    .toMatchObject({ range: 0, window: period });
  await page.getByRole("tab", { name: "费用", exact: true }).click();
  await expect
    .poll(() => page.evaluate(() => window.overviewReads.at(-1)))
    .toMatchObject({ metric: "cost", window: period });
  await page.getByRole("tab", { name: "3d", exact: true }).click();
  await expect
    .poll(() => page.evaluate(() => window.overviewReads.at(-1)?.range))
    .toBe(72);
  expect(
    await page.evaluate(() => window.overviewReads.at(-1)?.window),
  ).toBeUndefined();
});

test("log and trend views share the same interval and clear both endpoints on preset change", async ({
  page,
}) => {
  await page.goto(
    "/tests/frontend/requests.html#/requests?range=all&source=gateway",
  );
  await openRange(page, "时间范围");
  await choosePeriod(page);
  await expect
    .poll(() => page.evaluate(() => window.requestQueries.at(-1)))
    .toMatchObject({ start, end });
  await expect(page).toHaveURL(/range=custom/);
  await page.evaluate(() => {
    window.location.hash += "&tab=trends";
  });
  const trigger = page.getByRole("combobox", {
    name: "请求时间范围",
    exact: true,
  });
  await expect(trigger).toContainText("10:35");
  await trigger.click();
  await page.getByRole("option", { name: /编辑时间范围/ }).click();
  await expect(page.getByLabel("开始时间", { exact: true })).toHaveValue(
    "2026-10-19T07:15",
  );
  await page.getByRole("button", { name: "取消", exact: true }).click();
  await trigger.click();
  await page.getByRole("option", { name: "最近 7 天", exact: true }).click();
  await expect(page).toHaveURL(/range=7/);
  await expect(page).not.toHaveURL(/start=|end=/);
});

test("project details and calls query the selected dates before pagination", async ({
  page,
}) => {
  await page.goto("/tests/frontend/tables.html?mode=projects-page#/projects");
  await page.getByRole("button", { name: "查看项目", exact: true }).click();
  await openRange(page, "项目历史日期");
  await choosePeriod(page);
  for (const feature of ["projects", "project", "calls"]) {
    await expect
      .poll(() =>
        page.evaluate(
          (name) =>
            window.scopeQueries.filter((q) => q.feature === name).at(-1)?.query,
          feature,
        ),
      )
      .toMatchObject({ window: period });
  }
});

test("calendar selections include both civil days and survive provider navigation", async ({
  page,
}) => {
  await page.goto(
    "/tests/frontend/tables.html?mode=provider-history#/providers",
  );
  await page.getByRole("tab", { name: "调用统计", exact: true }).click();
  await openRange(page, "供应商调用日期");
  await page.getByLabel("开始时间", { exact: true }).fill("2026-10-19T07:15");
  await page.locator('button[data-day="2026-10-18"]').click();
  await page.locator('button[data-day="2026-10-20"]').click();
  await expect(page.getByLabel("结束时间", { exact: true })).toHaveValue(
    "2026-10-21T00:00",
  );
  await page.getByRole("button", { name: "应用", exact: true }).click();
  await page.getByRole("link", { name: "未归属调用 · 2 次" }).click();
  await expect
    .poll(() =>
      page.evaluate(
        () =>
          window.scopeQueries
            .filter((q) => q.feature === "provider-usage")
            .at(-1)?.query,
      ),
    )
    .toMatchObject({
      window: "2026-10-17T16:00:00.000Z/2026-10-20T16:00:00.000Z",
      providerId: "_unknown",
    });
});

test("MCP keeps custom session starts through detail navigation and clears the range", async ({
  page,
}) => {
  await page.goto("/tests/frontend/tables.html?mode=mcp-page#/mcp");
  await openRange(page, "MCP 会话开始范围");
  await choosePeriod(page);
  await expect(page).toHaveURL(/window=/);
  await page.getByRole("link", { name: "Fixture MCP", exact: true }).click();
  await expect(
    page.getByRole("region", { name: "MCP 聚合详情" }),
  ).toBeVisible();
  await expect
    .poll(() =>
      page.evaluate(
        () =>
          window.scopeQueries.filter((q) => q.feature === "mcp").at(-1)?.query,
      ),
    )
    .toMatchObject({ window: period });
  await page.getByRole("combobox", { name: "MCP 会话开始范围" }).click();
  await page.getByRole("option", { name: "全部会话", exact: true }).click();
  await expect(page).not.toHaveURL(/window=/);
});

test("custom journal periods require an explicit run and do not change schedules", async ({
  page,
}) => {
  await page.clock.setFixedTime(new Date("2026-10-25T03:15:00Z"));
  await page.goto(
    "/tests/frontend/tables.html?mode=workspace&platform&consumers&multiJournal#/extensions/org.example.platform-fixture/notes",
  );
  await openRange(page, "手动整理范围");
  await choosePeriod(page);
  expect(await page.evaluate(() => window.journalRun)).toBeUndefined();
  await page.getByRole("button", { name: "立即整理" }).click();
  await expect
    .poll(() => page.evaluate(() => window.journalRun))
    .toEqual({ kind: "run-journal", window: period });
  await expect(page.getByText(/本次未调用模型/)).toBeVisible();
});

test("session starts use the same Shanghai clock in a different system time zone", async ({
  browser,
}) => {
  const page = await browser.newPage({ timezoneId: "America/Los_Angeles" });
  try {
    await page.goto("/tests/frontend/session-navigation.html");
    await openRange(page, "会话开始日期");
    await choosePeriod(page);
    await expect
      .poll(() => page.evaluate(() => window.sessionNav.queries.at(-1)?.window))
      .toBe(period);
    await page
      .getByRole("combobox", { name: "会话开始日期", exact: true })
      .click();
    await page.getByRole("option", { name: "近 7 天", exact: true }).click();
    await expect
      .poll(() => page.evaluate(() => window.sessionNav.queries.at(-1)?.days))
      .toBe(7);
    expect(
      await page.evaluate(() => window.sessionNav.queries.at(-1)?.window),
    ).toBeUndefined();
  } finally {
    await page.close();
  }
});

test("activity snapshot can query a fixed interval longer than 24 hours", async ({
  page,
}) => {
  await page.goto(
    "/tests/frontend/domain-readonly.html?unified=1&activityMany=1",
  );
  await page.getByRole("button", { name: "查看活动快照", exact: true }).click();
  await openRange(page, "活动时间范围");
  await choosePeriod(page);
  await expect
    .poll(() =>
      page.evaluate(() => window.domainFixture.activityQueries.at(-1)),
    )
    .toMatchObject({ window: period, rangeSeconds: 0 });
  await expect(
    page.getByLabel("活动范围与单位说明", { exact: true }),
  ).toContainText("时间未知");
});

test("an incomplete custom bookmark can be corrected without issuing an unbounded query", async ({
  page,
}) => {
  await page.goto(
    "/tests/frontend/requests.html#/requests?range=custom&tab=trends&source=gateway",
  );
  await expect(page.getByText("选择起止时间后应用筛选。")).toBeVisible();
  expect(await page.evaluate(() => window.requestQueries.length)).toBe(0);
  await openRange(page, "请求时间范围");
  await choosePeriod(page);
  await expect
    .poll(() => page.evaluate(() => window.requestQueries.at(-1)))
    .toMatchObject({ start, end });
});
