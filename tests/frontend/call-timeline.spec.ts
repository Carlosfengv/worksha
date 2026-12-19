import { expect, test } from "@playwright/test";
import type {} from "./activity-fixture";
import {
  activeAt,
  collectSpans,
  layoutTimeline,
  series,
  timelineAt,
  type Span,
} from "../../src/features/observation/call-timeline";
import type {
  GatewayActivity,
  NativeActivity,
} from "../../src/features/observation/types";

test("sub-poll calls, simultaneous boundaries and parallel tools use one clock", () => {
  const base: Span = {
    lane: "one",
    agent: "OpenCode",
    session: "one",
    model: null,
    task: "task",
    source: "native",
    kind: "tool",
    label: "Read",
    start: 20_000,
    end: 20_020,
  };
  const spans = [
    base,
    { ...base, start: 20_010, end: 25_000 },
    { ...base, start: 20_020, end: null },
  ];
  const graph = layoutTimeline(spans, 60_000);
  expect(graph.peak).toBe(1);
  expect(graph.lanes[0].tracks).toBe(2);
  expect(graph.steps.map((s) => s.heights.at(-1))).toEqual([1, 1, 1, 1]);
  expect(graph.steps.map((s) => s.activities)).toEqual([1, 2, 2, 1]);
  expect(spans.filter((s) => activeAt(s, 20_020))).toEqual(spans.slice(1));
});

test("each session contributes one phase at a time, including at simultaneous boundaries", () => {
  const base: Span = {
    lane: "a",
    session: "a",
    agent: "OpenCode",
    model: "model",
    task: "task",
    source: "native",
    kind: "pending",
    label: "Read",
    start: 0,
    end: 110_000,
  };
  const graph = layoutTimeline(
    [
      base,
      { ...base, kind: "tool", start: 70_000, end: 90_000 },
      { ...base, kind: "approval", start: 75_000, end: 80_000 },
      {
        ...base,
        lane: "b",
        session: "b",
        kind: "model",
        start: 75_000,
        end: 90_000,
      },
      {
        ...base,
        lane: "c",
        session: "c",
        kind: "response",
        start: 90_000,
        end: 90_001,
      },
      { ...base, lane: "d", session: "d", start: 75_000, end: 75_000 },
      { ...base, lane: "unlinked", session: null, kind: "model", end: null },
    ],
    120_000,
  );
  expect(graph.peak).toBe(2);
  for (const [at, kinds] of [
    [60_000, ["pending"]],
    [70_000, ["tool"]],
    [75_000, ["approval", "model"]],
    [80_000, ["tool", "model"]],
    [90_000, ["pending", "response"]],
    [90_001, ["pending"]],
    [110_000, []],
  ] as const) {
    const current = timelineAt(graph, at);
    expect(current.sessions).toBe(kinds.length);
    expect(current.unlinked).toBe(1);
    expect(current.counts).toEqual(
      series.map((kind) => kinds.filter((k) => k === kind).length),
    );
  }
  expect(timelineAt(graph, 75_000).activities).toBe(5);
});

test("a quiet turn stays continuous during tools, a partial return and the handoff to the next request", () => {
  const row = {
    agentId: "claude",
    agentProductId: "claude-code-cli",
    sessionId: "claude:one",
    messageStartedAt: new Date(1000).toISOString(),
    eventAt: new Date(2000).toISOString(),
    phase: "tool_requested",
    title: "长任务",
    stale: false,
    spans: ["Read", "Grep"].map((tool) => ({
      startMs: 2000,
      endMs: null,
      phase: "tool_requested",
      tool,
      returned: false,
    })),
  } as NativeActivity;
  const gateway = {
    request: {
      id: "next",
      agentId: "claude",
      agentProductId: null,
      sessionId: row.sessionId,
      status: "in_progress",
      startedAt: new Date(160_000).toISOString(),
    },
    phase: "streaming",
  } as GatewayActivity;
  const at = (now: number, requests: GatewayActivity[] = []) => {
    const spans = collectSpans(
      { gatewayActivities: requests, nativeActivities: [row] },
      [],
      { scope: "all", filter: "all", now, products: [], names: {} },
    );
    return layoutTimeline(spans, now);
  };
  expect(timelineAt(at(122_000), 122_000)).toMatchObject({
    sessions: 1,
    activities: 2,
  });
  row.phase = "tool_returned";
  row.eventAt = new Date(75_000).toISOString();
  Object.assign(row.spans![0], { endMs: 75_000, returned: true });
  const partial = at(122_000);
  expect(partial.peak).toBe(1);
  expect(timelineAt(partial, 122_000)).toMatchObject({
    sessions: 1,
    activities: 1,
  });
  row.eventAt = new Date(125_000).toISOString();
  Object.assign(row.spans![1], { endMs: 125_000, returned: true });
  const resumed = at(172_000, [gateway]);
  expect(resumed.lanes).toHaveLength(1);
  expect(resumed.steps.map((s) => [s.at, s.heights.at(-1)])).toEqual([
    [112_000, 1],
    [125_000, 1],
    [160_000, 1],
  ]);
  expect(timelineAt(resumed, 159_999).counts[series.indexOf("other")]).toBe(1);
  expect(timelineAt(resumed, 160_000).counts[series.indexOf("model")]).toBe(1);
  row.eventAt = new Date(180_000).toISOString();
  for (const phase of [
    "waiting_input",
    "cancelled",
    "error",
    "reply_recorded",
  ]) {
    row.phase = phase;
    const closed = at(182_000);
    expect(timelineAt(closed, 179_999).sessions).toBe(1);
    expect(timelineAt(closed, 180_000).sessions).toBe(0);
  }
});

test("gateway tool waits end on continuation and never bridge different user turns", () => {
  const first = {
    request: {
      agentId: "claude",
      id: "a",
      sessionId: "claude:one",
      activityMessage: { id: "turn", startedAt: new Date(1000).toISOString() },
      startedAt: new Date(1000).toISOString(),
      endedAt: new Date(2000).toISOString(),
      status: "success",
    },
    toolNames: ["Bash"],
    phase: "ended",
  } as GatewayActivity;
  const next = {
    ...first,
    request: {
      ...first.request,
      id: "b",
      startedAt: new Date(130_000).toISOString(),
      endedAt: new Date(135_000).toISOString(),
    },
    toolNames: [],
  };
  const graph = (...gatewayActivities: GatewayActivity[]) =>
    layoutTimeline(
      collectSpans({ gatewayActivities, nativeActivities: [] }, [], {
        scope: "gateway",
        filter: "all",
        now: 140_000,
        products: [],
        names: {},
      }),
      140_000,
    );
  expect(
    timelineAt(graph(first), 140_000).counts[series.indexOf("pending")],
  ).toBe(1);
  expect(timelineAt(graph(first, next), 129_999).sessions).toBe(1);
  expect(timelineAt(graph(next, first), 135_000).sessions).toBe(0);
  next.request.activityMessage = {
    id: "other",
    startedAt: next.request.startedAt,
  };
  expect(timelineAt(graph(first, next), 129_999).sessions).toBe(0);
  expect(timelineAt(graph({ ...first, stale: true }), 140_000).sessions).toBe(
    0,
  );
});

test("linked requests replace only overlapping processing; proposals, results and stale events stay distinct", () => {
  const identity = {
    agentId: "claude",
    agentProductId: "claude-code-cli",
    sessionId: "claude:one",
    model: "m",
  };
  const gateway = {
    request: {
      ...identity,
      id: "a",
      status: "success",
      startedAt: new Date(12000).toISOString(),
      endedAt: new Date(16000).toISOString(),
      ttftMs: 1000,
    },
    phase: "ended",
  } as GatewayActivity;
  const row = {
    ...identity,
    title: "保持关联会话的标题",
    eventAt: new Date(16000).toISOString(),
    phase: "tool_requested",
    spans: [
      {
        startMs: 10000,
        endMs: 16000,
        phase: "processing",
        tool: null,
        returned: false,
      },
      {
        startMs: 16000,
        endMs: null,
        phase: "tool_requested",
        tool: "Read",
        returned: false,
      },
    ],
  } as NativeActivity;
  const data = {
    gatewayActivities: [gateway, gateway],
    nativeActivities: [row],
  };
  const options = {
    scope: "all" as const,
    now: 20000,
    filter: "all",
    products: [],
    names: {},
  };
  const spans = collectSpans(data, [], options);
  expect(spans.map((s) => [s.start, s.end, s.kind])).toEqual([
    [12000, 13000, "response"],
    [13000, 16000, "model"],
    [10000, 12000, "other"],
    [16000, null, "pending"],
  ]);
  expect(layoutTimeline(spans, 20000).peak).toBe(1);
  const gatewayOnly = collectSpans(data, [], { ...options, scope: "gateway" });
  expect(layoutTimeline(gatewayOnly, 20000).lanes[0].title).toBe(row.title);
  row.stale = true;
  expect(collectSpans(data, [], options).some((s) => activeAt(s, 20000))).toBe(
    false,
  );
  expect(
    collectSpans(data, [], { ...options, filter: "claude-code-desktop" }),
  ).toHaveLength(0);
  row.stale = false;
  const newest = {
    ...row,
    phase: "cancelled",
    eventAt: new Date(19_000).toISOString(),
    spans: [],
  };
  expect(
    collectSpans(
      { ...data, nativeActivities: [newest, row] },
      [],
      options,
    ).some((s) => activeAt(s, options.now)),
  ).toBe(false);
});

const url = "/tests/frontend/tables.html?mode=activity&timeline#/overview";

for (const reducedMotion of ["no-preference", "reduce"] as const) {
  test(`session labels stay in place and move together on expiry (${reducedMotion})`, async ({
    page,
  }) => {
    await page.emulateMedia({ reducedMotion });
    await page.goto(url.replace("&timeline", "&sessionLanes"));
    const panel = page.getByRole("region", { name: "调用时间线" });
    const buttons = panel.getByRole("button", { name: /Codex/ });
    const labels = () =>
      buttons.evaluateAll((nodes) =>
        nodes.map((node) => node.getAttribute("aria-label")?.split(" · ")[0]),
      );
    await expect.poll(labels).toEqual(["排查构建", "核对文档"]);
    await expect(buttons.first()).toContainText("排查构建");
    await expect(buttons.first()).not.toContainText("Codex");
    await expect(buttons.first()).not.toContainText("当前消息与会话名不同");
    const selected = panel.getByRole("button", { name: /^核对文档/ });
    await selected.click();
    const top = (await selected.boundingBox())!.y;
    await page.evaluate(() => {
      window.timelineStep = "complete";
    });
    await expect
      .poll(labels)
      .toEqual([
        "排查构建",
        "核对文档",
        "刚加入的会话标题很长也应保持紧凑布局",
      ]);
    expect((await selected.boundingBox())!.y).toBeCloseTo(top, 0);
    await expect(selected).toHaveAttribute("aria-expanded", "true");
    await expect(buttons.last()).toHaveAttribute(
      "title",
      /^刚加入的会话标题很长也应保持紧凑布局/,
    );
    const positions = await selected.evaluate((button) => {
      const row = button.parentElement!;
      const list = row.parentElement!;
      return new Promise<number[]>((resolve) => {
        const observer = new MutationObserver(() => {
          if (list.children.length !== 2) return;
          observer.disconnect();
          const ys: number[] = [];
          const start = performance.now();
          function sample() {
            ys.push(row.getBoundingClientRect().top);
            if (performance.now() - start < 420) requestAnimationFrame(sample);
            else resolve(ys);
          }
          requestAnimationFrame(sample);
        });
        observer.observe(list, { childList: true });
        window.timelineStep = "expire";
      });
    });
    const end = positions.at(-1)!;
    expect(end).toBeLessThan(top - 20);
    expect(positions.some((y) => y > end + 0.5 && y < top - 0.5)).toBe(
      reducedMotion === "no-preference",
    );
    await expect(selected).toBeFocused();
    await expect(selected).toHaveAttribute("aria-expanded", "true");
  });
}
test("a snapshot interruption clears replay without reshuffling live sessions", async ({
  page,
}) => {
  await page.goto(url.replace("&timeline", "&sessionLanes"));
  const panel = page.getByRole("region", { name: "调用时间线" });
  const buttons = panel.getByRole("button", { name: /Codex/ });
  await expect(buttons).toHaveCount(2);
  await page.evaluate(() => {
    window.timelineStep = "complete";
  });
  await expect(buttons).toHaveCount(3);
  const original = await buttons.allTextContents();
  await panel.getByRole("slider").press("Home");
  await page.evaluate(() => {
    window.activityCase = "error";
  });
  await expect(panel).toContainText("快照已过期");
  await expect(buttons).toHaveCount(0);
  await page.evaluate(() => {
    window.activityCase = "parallel";
    document.dispatchEvent(new Event("visibilitychange"));
  });
  await expect(buttons).toHaveCount(3, { timeout: 10_000 });
  await expect(panel.getByRole("button", { name: "回到实时" })).toBeDisabled();
  expect(await buttons.allTextContents()).toEqual(original);
});

test("concurrent requests show observed execution, pending results and explicit approvals separately", async ({
  page,
}, testInfo) => {
  await page.setViewportSize({ width: 1280, height: 860 });
  await page.goto(url);
  const panel = page.getByRole("region", { name: "调用时间线" });
  await expect(panel.getByRole("button", { name: /^修复登录/ })).toBeVisible();
  await expect(panel.locator("strong")).toHaveText("2");
  await expect(panel).toContainText("4 项活动");
  await panel.getByRole("button", { name: /OpenCode/ }).click();
  await expect(panel).toContainText("3 项并行");
  await expect(panel).toContainText("待工具返回 Read");
  await expect(panel).toContainText("等待审批 Bash");
  await expect(panel.getByTitle(/工具执行 · Grep/)).toHaveCount(1);
  await expect(panel.getByTitle(/工具执行 · Bash/)).toHaveCount(0);
  await expect(panel.getByTitle(/工具执行 · 生成工具参数/)).toHaveCount(0);
  await panel.screenshot({ path: testInfo.outputPath("timeline.png") });
});

test("timeline rolls, freezes, seeks, replays and returns to fresh data", async ({
  page,
}) => {
  await page.setViewportSize({ width: 1280, height: 860 });
  await page.goto(url);
  const panel = page.getByRole("region", { name: "调用时间线" });
  const slider = panel.getByRole("slider");
  await expect(
    panel.getByRole("img", { name: "进行中会话，窗口峰值 2" }),
  ).toBeVisible();
  await expect(panel.getByText("生成工具参数", { exact: true })).toHaveCount(1);
  await expect(slider).toHaveValue("60000");
  const before = await slider.getAttribute("aria-valuetext");
  await expect(slider).not.toHaveAttribute("aria-valuetext", before!);
  await panel.getByRole("button", { name: /OpenCode/ }).click();
  await expect(panel).toContainText("窗口内已返回 1 个工具结果");
  const chart = (await panel
    .getByRole("img", { name: /进行中会话/ })
    .boundingBox())!;
  await page.mouse.move(chart.x + chart.width * 0.75, chart.y + 20);
  await page.mouse.down();
  await page.mouse.move(chart.x + chart.width * 0.5, chart.y + 20);
  await page.mouse.up();
  await expect(panel).toContainText("已暂停");
  expect(Math.abs(Number(await slider.inputValue()) - 30000)).toBeLessThan(200);
  await slider.press("Home");
  await expect(panel).toContainText("已暂停");
  await expect(slider).toHaveValue("0");
  await panel.getByRole("button", { name: "3× 回放" }).click();
  await expect.poll(() => slider.inputValue()).not.toBe("0");
  await panel.getByRole("button", { name: "暂停" }).click();
  const paused = await slider.inputValue();
  const reads = await page.evaluate(() => window.overviewReads.length);
  await page.evaluate(() => {
    window.activityCase = "empty";
  });
  await expect
    .poll(() => page.evaluate(() => window.overviewReads.length))
    .toBeGreaterThan(reads);
  await expect(slider).toHaveValue(paused);
  await expect(panel).toContainText("Grep");
  await panel.getByRole("button", { name: "回到实时" }).click();
  await expect(slider).toHaveCount(0);
  await expect(panel).not.toContainText("Grep");
});

test("history skips gaps, respects link scope and fits a narrow overview", async ({
  page,
}) => {
  await page.setViewportSize({ width: 760, height: 660 });
  await page.goto(url);
  const panel = page.getByRole("region", { name: "调用时间线" });
  await expect(panel.getByRole("slider")).toBeVisible();
  expect(await panel.evaluate((el) => el.scrollWidth <= el.clientWidth)).toBe(
    true,
  );
  await panel.getByRole("button", { name: "上一段有活动的时间" }).click();
  await expect(panel).toContainText("archived-model");
  await expect(panel).not.toContainText("Grep");
  await panel.getByRole("button", { name: "下一段有活动的时间" }).click();
  await expect(panel).toContainText("Grep");
  await panel.getByRole("slider").press("ArrowLeft");
  await page.getByRole("tab", { name: "模型服务分发", exact: true }).click();
  await expect(panel).not.toContainText("已暂停");
  await expect(panel).not.toContainText("Grep");
  await expect(panel).toContainText("生成工具参数");
  await page.getByRole("tab", { name: "官方订阅直连", exact: true }).click();
  await expect(panel.getByRole("slider")).toHaveCount(0);
  await expect(panel).not.toContainText("生成工具参数");
});

test("disabled sources and a failed overview cannot replay cached native data", async ({
  page,
}) => {
  await page.goto(url.replace("&timeline", "&sourceState=disabled&timeline"));
  const panel = page.getByRole("region", { name: "调用时间线" });
  await expect(panel).toContainText("部分来源");
  await expect(panel).not.toContainText("Grep");
  await expect(panel).not.toContainText("修复登录");
  await panel.getByRole("slider").press("Home");
  await page.evaluate(() => {
    window.activityCase = "error";
  });
  await expect(panel).toContainText("快照已过期");
  await expect(panel.getByRole("slider")).toHaveCount(0);
});
