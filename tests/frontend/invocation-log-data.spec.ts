import { expect, test } from "@playwright/test";
import { observationApi } from "../../src/features/observation/api";
import { readInvocations } from "../../src/features/observation/invocation-log-data";
import type {
  RequestDashboard,
  RequestRecord,
} from "../../src/features/observation/request-types";
import { sessionsApi } from "../../src/features/sessions/api";
import type { NativeCall } from "../../src/features/sessions/types";
import { requestDashboard as dashboardFixture } from "./request-fixture";

const requestDashboard = observationApi.requestDashboard;
const calls = sessionsApi.calls;
test.afterEach(() => {
  observationApi.requestDashboard = requestDashboard;
  sessionsApi.calls = calls;
});

const time = (value: number) => `2026-11-28T00:0${value}:00Z`;
const model = (value: number): RequestRecord =>
  ({ id: String(value), startedAt: time(value) }) as RequestRecord;
const tool = (value: number): NativeCall =>
  ({ id: String(value), timestamp: time(value), kind: "mcp" }) as NativeCall;

test("merges model records and native tools in time order across cursor boundaries", async () => {
  observationApi.requestDashboard = async (query) => {
    if (query.snapshot) expect(query.snapshot).toBe("stable-model");
    return {
      items: query.cursor ? [model(3), model(1)] : [model(9), model(5)],
      total: 4,
      snapshot: "stable-model",
      nextCursor: query.cursor ? null : "model-next",
      sourceError: null,
      asOf: time(9),
    } as RequestDashboard;
  };
  sessionsApi.calls = async (query) => {
    expect(query.excludeModels).toBe(true);
    return {
      items:
        query.cursor === "tools-next"
          ? [tool(6), tool(4), tool(2)]
          : [tool(8), tool(7)],
      firstCursor: "tools-first",
      nextCursor: query.cursor === "tools-next" ? null : "tools-next",
      total: 5,
      asOf: time(9),
      coverage: "native_history",
      summary: null,
      missingCounts: 0,
    };
  };
  const query = { kind: "all", readNative: true } as const;
  const first = await readInvocations(query);
  expect(first.items.map(({ id }) => id)).toEqual([
    "model:9",
    "native:8",
    "native:7",
  ]);
  const second = await readInvocations(query, first.nextCursor!);
  const third = await readInvocations(query, second.nextCursor!);
  expect([...second.items, ...third.items].map(({ id }) => id)).toEqual([
    "native:6",
    "model:5",
    "native:4",
    "model:3",
    "native:2",
    "model:1",
  ]);
  expect(third.total).toBe(9);
  expect(third.nextCursor).toBeNull();
});

test("marks partial coverage when only one source can be read", async () => {
  observationApi.requestDashboard = async () => {
    throw Error("request source unavailable");
  };
  sessionsApi.calls = async () => ({
    items: [tool(4)],
    total: 1,
    asOf: time(9),
    coverage: "native_history",
    summary: null,
    missingCounts: 0,
    nextCursor: null,
  });
  const page = await readInvocations({ kind: "all", readNative: true });
  expect(page.coverage).toBe("partial");
  expect(page.items.map(({ id }) => id)).toEqual(["native:4"]);
});

test("filters source at the read boundary and keeps a native session scope", async () => {
  const sources: (string | undefined)[] = [];
  const session = "claude:fixture";
  let nativeReads = 0;
  observationApi.requestDashboard = async (query) => {
    sources.push(query.source);
    expect(query.session).toBe(session);
    return {
      items: [model(9)],
      total: 1,
      snapshot: "fixture-model",
      nextCursor: null,
      sourceError: null,
      asOf: time(9),
    } as RequestDashboard;
  };
  sessionsApi.calls = async (query) => {
    nativeReads += 1;
    expect(query.sessionId).toBe(session);
    expect(query.excludeModels).toBe(true);
    return {
      items: [tool(4)],
      total: 1,
      asOf: time(9),
      coverage: "native_history",
      summary: null,
      missingCounts: 0,
      nextCursor: null,
    };
  };
  const query = { kind: "all", readNative: true, session } as const;
  const gateway = await readInvocations({ ...query, source: "gateway" });
  expect(gateway.items.map(({ id }) => id)).toEqual(["model:9"]);
  expect(nativeReads).toBe(0);
  const native = await readInvocations({ ...query, source: "native" });
  expect(native.items.map(({ id }) => id)).toEqual(["model:9", "native:4"]);
  expect(nativeReads).toBe(1);
  expect(sources).toEqual(["gateway", "native"]);
});

test("keeps the model summary on native-only pages and forwards native providers", async () => {
  const reads: { snapshot?: string; provider?: string }[] = [];
  const fixture = dashboardFixture({}, []);
  const summary = { ...fixture.summary, requests: 1 };
  observationApi.requestDashboard = async (query) => {
    reads.push(query);
    return {
      ...fixture,
      items: [model(9)],
      total: 1,
      summary,
      snapshot: "stable",
    };
  };
  sessionsApi.calls = async (query) => ({
    items: query.cursor === "native-next" ? [tool(1)] : [tool(5)],
    total: 2,
    firstCursor: "native-first",
    nextCursor: query.cursor === "native-next" ? null : "native-next",
    summary: null,
    asOf: time(9),
    coverage: "native_history",
    missingCounts: 0,
  });
  const query = { kind: "all", readNative: true, source: "native" } as const;
  const first = await readInvocations(query);
  const second = await readInvocations(query, first.nextCursor!);
  const previous = await readInvocations(query, first.firstCursor!);
  expect(second.items.map(({ id }) => id)).toEqual(["native:1"]);
  expect(second.total).toBe(3);
  expect(second.summary).toEqual(summary);
  expect(second.modelSnapshot).toBe("stable");
  expect(previous.items).toEqual(first.items);
  expect(reads.slice(1).map(({ snapshot }) => snapshot)).toEqual([
    "stable",
    "stable",
  ]);
  await readInvocations({ ...query, provider: "recorded-provider-key" });
  expect(reads.at(-1)).toMatchObject({
    source: "native",
    provider: "recorded-provider-key",
  });
});
