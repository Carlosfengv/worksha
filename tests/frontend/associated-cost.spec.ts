import { expect, test } from "@playwright/test";

test("the cost disclosure fills its container at narrow and wide window widths", async ({
  page,
}) => {
  await page.goto(
    "/tests/frontend/tables.html?mode=activity&fees=1#/agents/claude-code-cli?tab=overview",
  );
  const cost = page.getByLabel("关联费用", { exact: true });
  const toggle = cost.getByRole("button", { name: "费用统计依据" });
  for (const width of [720, 1280]) {
    await page.setViewportSize({ width, height: 860 });
    for (const expanded of ["false", "true"] as const) {
      await expect(toggle).toHaveAttribute("aria-expanded", expanded);
      await expect
        .poll(async () => {
          const [region, trigger] = await Promise.all([
            cost.boundingBox(),
            toggle.boundingBox(),
          ]);
          return region && trigger
            ? Math.abs(region.width - trigger.width)
            : Infinity;
        })
        .toBeLessThanOrEqual(1);
      await toggle.click();
    }
  }
});

test("Agent keeps response and gateway costs separate, including actual zero and tiny estimates", async ({
  page,
}) => {
  await page.goto(
    "/tests/frontend/tables.html?mode=activity&fees=1#/agents/claude-code-cli?tab=overview",
  );
  const cost = page.getByLabel("关联费用", { exact: true });
  await expect(cost).toContainText("0 USD");
  await expect(cost.getByTitle("0.000000004 USD", { exact: true })).toHaveText(
    "< 0.0001 USD",
  );
  await expect(cost).toContainText("原生覆盖未确认");
  await cost.getByRole("button", { name: "费用统计依据" }).click();
  await expect(cost).toContainText("这些响应不再增加费用或计价未知次数");
  await page.getByRole("tab", { name: "用量与额度", exact: true }).click();
  const usage = page.getByLabel("模型调用费用", { exact: true });
  await expect(page.getByLabel("模型用量来源")).toContainText("全部来源");
  await page.getByLabel("模型用量来源").click();
  await page
    .getByRole("option", { name: "原生记录 · 官方 / 第三方", exact: true })
    .click();
  await expect(usage).toContainText("计价未知");
  await expect(usage).toContainText("2 次");
  await expect(page.getByLabel("模型用量来源")).toHaveAttribute(
    "aria-expanded",
    "false",
  );
  await page.getByLabel("模型用量来源").click();
  await page
    .getByRole("option", { name: "本地网关 · 上游服务", exact: true })
    .click();
  await expect(usage.getByTitle("0.000000004 USD", { exact: true })).toHaveText(
    "< 0.0001 USD",
  );
  await expect(usage).toContainText("1 次");
  await page.getByRole("button", { name: "用量详情 model-cost" }).click();
  await expect(page.getByRole("dialog")).toContainText("0.000000004 USD");
});

test("Session fee view does not reuse another Session's known cost and links to scoped gateway requests", async ({
  page,
}) => {
  await page.goto(
    "/tests/frontend/tables.html?mode=activity&fees=1#/sessions/claude%3Aa",
  );
  await page.getByRole("tab", { name: /^上下文与文件/ }).click();
  await page.getByRole("button", { name: "费用", exact: true }).click();
  await expect(
    page
      .getByLabel("关联费用", { exact: true })
      .getByTitle("0.000000004 USD", { exact: true }),
  ).toHaveText("< 0.0001 USD");
  await page.getByRole("link", { name: "查看网关调用", exact: true }).click();
  await expect(page).toHaveURL(
    /requests\?source=gateway&range=all&session=claude%3Aa/,
  );
  await page.goto(
    "/tests/frontend/tables.html?mode=activity&fees=1#/sessions/claude%3Ab",
  );
  await page.getByRole("tab", { name: /^上下文与文件/ }).click();
  await page.getByRole("button", { name: "费用", exact: true }).click();
  const cost = page.getByLabel("关联费用", { exact: true });
  await expect(cost).toContainText("未关联到网关调用，费用未知");
  await expect(cost).not.toContainText("0.000000004");
  await page.setViewportSize({ width: 390, height: 844 });
  expect(
    await page.evaluate(
      () => document.documentElement.scrollWidth <= window.innerWidth,
    ),
  ).toBeTruthy();
});

test("Project fees retain scope and unknown coverage in its overview and the list follows the prototype", async ({
  page,
}) => {
  await page.goto(
    "/tests/frontend/tables.html?mode=projects-page&fees=1#/projects/fixture-project",
  );
  const cost = page.getByLabel("关联费用", { exact: true });
  await expect(cost.getByTitle("0.000000004 USD", { exact: true })).toHaveText(
    "< 0.0001 USD",
  );
  await page.getByLabel("项目 Agent", { exact: true }).click();
  await page.getByRole("option", { name: "客户端未知", exact: true }).click();
  await expect(cost).toContainText("未关联到网关调用，费用未知");
  await expect(cost).not.toContainText("0.000000004");
  await page.getByRole("button", { name: "全部项目", exact: true }).click();
  await expect(
    page
      .getByRole("region", { name: "项目监控列表" })
      .getByRole("columnheader"),
  ).toHaveText([
    "项目名称与路径",
    "活跃 Agents",
    "会话数",
    "逐响应 Token",
    "转录占用",
  ]);
  await page.setViewportSize({ width: 390, height: 844 });
  expect(
    await page.evaluate(
      () => document.documentElement.scrollWidth <= window.innerWidth,
    ),
  ).toBeTruthy();
});
