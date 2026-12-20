import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import test from "node:test";
import {
  applyHookEvent,
  publishSnapshot,
  statusLineSample,
} from "../sdk/plugins/examples/antigravity/bridge/hook.mjs";
import {
  buildFramedSnapshot,
  PRODUCTS,
  normalizeSession,
  extractMcpDescriptor,
} from "../sdk/plugins/examples/antigravity/bridge/normalize.mjs";

const bridge = path.resolve("sdk/plugins/examples/antigravity/bridge");
const now = "2026-12-12T00:00:00Z";
const response = {
  type: "PLANNER_RESPONSE",
  status: "DONE",
  model: "m1",
  step_index: 1,
  input_tokens: 100,
  cache_read_tokens: 300,
  output_tokens: 50,
  content: "reply",
};
const question = {
  type: "USER_INPUT",
  source: "USER_EXPLICIT",
  step_index: 0,
  content: "question",
};
const event = {
  conversationId: "demo",
  hookEventName: "PostInvocation",
  lastUserInput: "sensitive input",
};
const values = (rows, kind) =>
  rows.filter((r) => r.fact.kind === kind).map((r) => r.fact.value);
const lines = (rows) => rows.map((r) => JSON.stringify(r)).join("\n") + "\n";
const fixture = (t) => {
  const root = fs.mkdtempSync(
    path.join(
      process.env.LOCAL_AGENT_TEST_SCRATCH ?? os.tmpdir(),
      "agy-check-",
    ),
  );
  t.after(() => fs.rmSync(root, { recursive: true, force: true }));
  const directory = path.join(root, "out");
  const transcriptPath = path.join(root, "transcript.jsonl");
  const payload = { ...event, transcriptPath };
  const read = (name) => fs.readFileSync(path.join(directory, name), "utf8");
  const rows = () => {
    const frame = read("facts.jsonl")
      .trim()
      .split("\n")
      .map((s) => JSON.parse(s));
    assert.equal(frame[0].records, frame.length - 2);
    assert.equal(frame[0].snapshot, frame.at(-1).commit);
    return frame.slice(1, -1);
  };
  return { root, directory, transcriptPath, payload, read, rows };
};

test("Global hooks acknowledge IDE events without creating or refreshing an export", async (t) => {
  const { root, directory, payload, read } = fixture(t);
  const ide = path.join(root, "antigravity-ide", "transcript.jsonl");
  const env = { ...process.env, WORKSHA_ANTIGRAVITY_EXPORT_DIR: directory };
  const stop = { ...payload, hookEventName: "Stop", transcriptPath: ide };
  const result = execFileSync(
    process.execPath,
    [path.join(bridge, "hook.mjs")],
    {
      input: JSON.stringify(stop),
      env,
    },
  );
  assert.deepEqual(JSON.parse(result), { decision: "stop" });
  assert.equal(fs.existsSync(directory), false);
  await publishSnapshot({ directory, payload });
  const before = read("facts.jsonl");
  await publishSnapshot({
    directory,
    payload: {
      ...payload,
      transcriptPath: "/home/.gemini/antigravity-cli/transcript.jsonl",
      artifactDirectoryPath: ide,
    },
  });
  assert.equal(read("facts.jsonl"), before);
});

test("Sync freezes verified IDE history and never imports subsequent IDE messages", async (t) => {
  const { root, directory, payload, read, rows } = fixture(t);
  const transcriptPath = path.join(root, "antigravity-ide", "history.jsonl");
  fs.mkdirSync(path.dirname(transcriptPath));
  fs.writeFileSync(
    transcriptPath,
    lines([{ ...question, content: "new IDE text" }]),
  );
  const archived = { ...payload, transcriptPath, productId: PRODUCTS.ide };
  const history = normalizeSession(archived, lines([question, response]), now);
  const snapshot = buildFramedSnapshot(history, "archived");
  fs.mkdirSync(directory, { mode: 0o700 });
  fs.writeFileSync(path.join(directory, "facts.jsonl"), snapshot, {
    mode: 0o600,
  });
  fs.writeFileSync(
    path.join(directory, "sessions-index.json"),
    JSON.stringify({
      sessions: { demo: archived },
      bridgeVersion: "1.2.0",
      snapshotHash: createHash("sha256").update(snapshot).digest("hex"),
      metadataOnly: false,
    }),
    { mode: 0o600 },
  );
  await publishSnapshot({ directory, payload: event });
  assert.equal(read("facts.jsonl"), snapshot);
  await publishSnapshot({
    directory,
    payload: { ...payload, conversationId: "other" },
  });
  assert.deepEqual(
    values(rows(), "session").find((s) => s.nativeId === "demo"),
    values(history, "session")[0],
  );
  assert(!read("facts.jsonl").includes("new IDE text"));
  await publishSnapshot({ directory, metadataOnly: true });
  assert.deepEqual(
    values(rows(), "session").map((s) => s.nativeId),
    ["other"],
  );
  assert.equal(JSON.parse(read("status.json")).historyTruncated, true);
});

test("Only actual MCP executions count, matching IDs retain associations and failures", () => {
  const args = {
    ServerName: "srv",
    ToolName: "lookup",
    Arguments: { password: "secret" },
  };
  const toolCall = { id: "private-id", name: "call_mcp_tool", args };
  const eager = { id: "other-id", name: "mcp_my_server_read_file", args: {} };
  const state = { sessions: {} };
  const post = (toolCall, error) =>
    applyHookEvent(
      state,
      { ...event, hookEventName: "PostToolUse", toolCall, error },
      now,
    );
  post(toolCall, "failed");
  post(toolCall, "");
  post(eager, "");
  const rows = normalizeSession(
    state.sessions.demo,
    lines([
      {
        ...response,
        tool_calls: [toolCall, eager, { ...toolCall, id: "only-plan" }],
      },
      { type: "TOOL_RESULT", tool_call_id: toolCall.id, success: true },
    ]),
    now,
  );
  const calls = values(rows, "mcp-execution");
  assert.equal(calls.length, 2);
  assert.deepEqual(calls.map((c) => c.outcome).sort(), ["failure", "success"]);
  assert(
    calls.every(
      (c) => c.responseRef === "demo:response:1" && c.durationMs === null,
    ),
  );
  assert.equal(calls.find((c) => c.toolName === eager.name).serverRef, null);
  assert.equal(extractMcpDescriptor("mcp__srv__read", {}).serverName, "srv");
  assert(!/secret|private-id/.test(JSON.stringify(rows)));
});

test("Stop preserves background work, settles once, and returns a non-continuation decision on errors", (t) => {
  const { root, directory } = fixture(t);
  const state = { sessions: {} };
  applyHookEvent(state, { ...event, hookEventName: "SessionStart" }, now);
  for (const [fullyIdle, phase] of [
    [false, "running"],
    [undefined, "unknown"],
    [true, "idle"],
  ]) {
    applyHookEvent(
      state,
      { ...event, hookEventName: "Stop", fullyIdle },
      "2026-12-12T00:00:01Z",
    );
    assert.equal(state.sessions.demo.phase, phase);
  }
  assert.equal(state.sessions.demo.lastDurationMs, 1000);
  const config = JSON.parse(fs.readFileSync(path.join(bridge, "hooks.json")))[
    "worksha-readonly-bridge"
  ];
  assert.equal(config.Stop[0].command, "sh ./run-hook.sh --stop");
  fs.writeFileSync(directory, "not a directory");
  const stdout = execFileSync("/bin/sh", ["./run-hook.sh", "--stop"], {
    cwd: bridge,
    env: {
      HOME: root,
      PATH: path.dirname(process.execPath) + ":/usr/bin:/bin",
      WORKSHA_ANTIGRAVITY_EXPORT_DIR: directory,
    },
    input: "invalid",
    encoding: "utf8",
  });
  assert.equal(JSON.parse(stdout).decision, "stop");
});

test("Replays deduplicate identical steps, preserve unknown models and flag conflicting branches", () => {
  const normalize = (steps) =>
    normalizeSession({ ...event, modelName: "latest" }, lines(steps), now);
  const duplicate = normalize([response, response]);
  assert.equal(values(duplicate, "response").length, 1);
  assert.equal(values(duplicate, "session")[0].usage.totalTokens, "450");
  const conflict = normalize([
    response,
    { ...response, step_index: 2 },
    { ...response, model: undefined, content: "changed" },
  ]);
  assert.equal(values(conflict, "session")[0].partial, true);
  assert.equal(values(conflict, "session")[0].usage.totalTokens, null);
  assert.deepEqual(
    values(conflict, "response").map((r) => r.model),
    [null],
  );
});

test("Documented home paths, invalid traversal and missing transcripts", (t) => {
  const { root, directory, transcriptPath, rows } = fixture(t);
  fs.writeFileSync(transcriptPath, lines([question, response]));
  const run = (file) =>
    execFileSync(process.execPath, [path.join(bridge, "hook.mjs")], {
      env: {
        ...process.env,
        HOME: root,
        WORKSHA_ANTIGRAVITY_EXPORT_DIR: directory,
      },
      input: JSON.stringify({
        ...event,
        transcriptPath: file,
        workspacePaths: ["~/example"],
      }),
    });
  run("~/transcript.jsonl");
  assert.equal(values(rows(), "session")[0].usage.totalTokens, "450");
  assert.equal(
    values(rows(), "project")[0].pathHint,
    path.join(root, "example"),
  );
  for (const path of ["~/dir/../transcript.jsonl", "~/absent"]) {
    run(path);
    const session = values(rows(), "session")[0];
    assert.ok(session.partial);
    assert.equal(session.usage.totalTokens, null);
  }
});
test("One user turn retains tool-only calls, usage, timing and text across pages", () => {
  const user = { ...question, created_at: now };
  const report = (steps, extra = {}) =>
    normalizeSession({ ...event, ...extra }, lines(steps), now).find(
      (r) => r.fact.kind === "session",
    );
  const steps = [
    user,
    { ...response, content: "" },
    { ...response, step_index: 2 },
  ];
  const row = report(steps);
  assert.equal(row.conversation[1].text, null);
  assert.deepEqual(
    row.conversation.map((e) => e.turnId),
    ["0", "0", "0"],
  );
  assert.equal(row.activityTiming.messageStartedAtMs, Date.parse(now));
  assert.equal(row.activityTiming.outputTokens, "100");
  assert.equal(row.fact.value.usage.totalTokens, "900");
  assert.equal(
    report([...steps, { ...user, step_index: 3 }]).activityTiming.outputTokens,
    null,
  );
  const privateRow = report(steps, { metadataOnly: true });
  assert.equal(privateRow.activityTiming, undefined);
  assert.deepEqual(privateRow.conversation, []);
  const many = report([
    user,
    ...Array.from({ length: 40 }, (_, i) => ({
      ...response,
      step_index: i + 1,
    })),
  ]);
  assert.equal(many.fact.value.usage.totalTokens, "18000");
  assert.equal(many.fact.value.partial, false);
  assert.equal(many.conversation.length, 41);
  assert.equal(many.conversation[0].text, user.content);
  assert.equal(many.activityTiming.outputTokens, "2000");
  const content = "x".repeat(4095) + "😀" + "全文".repeat(5000);
  const full = report([
    { ...user, content },
    { ...response, content },
  ]);
  assert.equal(full.fact.value.partial, false);
  assert.equal(full.fact.value.usage.totalTokens, "450");
  assert.deepEqual(
    full.conversation.map((e) => e.text),
    [content, content],
  );
  const fallback = report([], { lastUserInput: content });
  assert.equal(fallback.conversation[0].text, content);
});

test("A large message cannot evict call usage and a partial export is replayed", async (t) => {
  const { directory, transcriptPath, payload, rows, read } = fixture(t);
  fs.writeFileSync(
    transcriptPath,
    lines([question, { ...response, content: "x".repeat(8 * 1024 * 1024) }]),
  );
  await publishSnapshot({ directory, payload });
  const session = () => rows().find((r) => r.fact.kind === "session");
  assert.equal(session().fact.value.partial, true);
  assert.equal(session().fact.value.usage.totalTokens, "450");
  assert.equal(values(rows(), "response").length, 1);
  assert.equal(JSON.parse(read("status.json")).partialSessions, 1);
  assert.ok(Buffer.byteLength(read("facts.jsonl")) <= 8 * 1024 * 1024);
  fs.writeFileSync(transcriptPath, lines([question, response]));
  await publishSnapshot({ directory });
  assert.equal(session().fact.value.partial, false);
  assert.equal(session().conversation.length, 2);
});

test("Prior sessions keep their measurements when the newest body fills the frame", async (t) => {
  const { root, directory, transcriptPath, payload, rows, read } = fixture(t);
  const prior = path.join(root, "prior.jsonl");
  fs.writeFileSync(
    prior,
    lines(
      Array.from({ length: 300 }, (_, step_index) => ({
        ...response,
        step_index,
      })),
    ),
  );
  await publishSnapshot({
    directory,
    payload: { ...payload, transcriptPath: prior, conversationId: "prior" },
    observedAt: now,
  });
  fs.writeFileSync(
    transcriptPath,
    lines([
      question,
      { ...response, content: "x".repeat(8 * 1024 * 1024 - 30000) },
    ]),
  );
  await publishSnapshot({
    directory,
    payload,
    observedAt: "2026-12-12T01:00:00Z",
  });
  const sessions = values(rows(), "session");
  assert.equal(sessions.length, 2);
  assert.equal(
    sessions.find((s) => s.nativeId === "prior").usage.totalTokens,
    "135000",
  );
  assert.equal(values(rows(), "response").length, 301);
  assert.equal(sessions.find((s) => s.nativeId === "demo").partial, true);
  assert.equal(
    JSON.parse(read("sessions-index.json")).sessions.demo.stamp,
    null,
  );
});

test("Large sessions retain a bounded recent window and other sessions, with no dangling links", async (t) => {
  const { directory, transcriptPath, payload, rows, read } = fixture(t);
  fs.writeFileSync(
    transcriptPath,
    lines(
      Array.from({ length: 4097 }, (_, i) => ({ ...response, step_index: i })),
    ),
  );
  await publishSnapshot({
    directory,
    payload: { ...event, conversationId: "other" },
    observedAt: now,
  });
  await publishSnapshot({ directory, payload });
  const result = rows();
  assert(result.length <= 4096);
  assert(Buffer.byteLength(read("facts.jsonl")) <= 8 * 1024 * 1024);
  assert.equal(values(result, "session").length, 2);
  const main = result.find(
    (r) => r.fact.kind === "session" && r.fact.value.nativeId === "demo",
  );
  assert(main.fact.value.partial);
  assert.equal(main.fact.value.usage.totalTokens, null);
  const ids = new Set(values(result, "response").map((r) => r.nativeId));
  assert(ids.has("demo:response:4096"));
  assert(main.conversation.every((e) => ids.has(e.responseId)));
  assert.equal(JSON.parse(read("status.json")).modelCalls, ids.size);
});

test("App and CLI SDK messages permit incremental turns without exporting system text", async (t) => {
  const { directory, payload, transcriptPath, read, rows } = fixture(t);
  const system = {
    type: "SYSTEM_MESSAGE",
    source: "SYSTEM_SDK",
    status: "DONE",
    step_index: 1,
    content: "private SDK instructions",
  };
  const first = [question, system, { ...response, step_index: 2 }];
  fs.writeFileSync(transcriptPath, lines(first));
  await publishSnapshot({ directory, payload });
  const next = [
    { ...question, step_index: 3, content: "follow up" },
    { ...system, step_index: 4 },
    { ...response, step_index: 5, output_tokens: 12 },
  ];
  fs.appendFileSync(transcriptPath, lines(next));
  const result = await publishSnapshot({ directory, payload, observedAt: now });
  assert.equal(result.incremental, 1);
  const session = rows().find((r) => r.fact.kind === "session");
  assert.deepEqual(
    session.conversation.map((m) => m.turnId),
    ["0", "0", "3", "3"],
  );
  assert.equal(session.activityTiming.outputTokens, "12");
  assert.equal(session.fact.value.usage.totalTokens, "862");
  assert.equal(JSON.parse(read("status.json")).modelCalls, 2);
  assert(
    ![read("facts.jsonl"), read("sessions-index.json")].some((text) =>
      text.includes(system.content),
    ),
  );
  fs.appendFileSync(
    transcriptPath,
    lines([{ type: "TOOL_RESULT", step_index: 6, tool_call_id: "new" }]),
  );
  assert.equal((await publishSnapshot({ directory, payload })).incremental, 0);
});

test("Concurrent writers, verified incremental appends, truncated rows and metadata-only privacy", async (t) => {
  const { directory, payload, transcriptPath, read, rows } = fixture(t);
  fs.writeFileSync(transcriptPath, lines([question, response]));
  await Promise.all([
    publishSnapshot({ directory, payload }),
    publishSnapshot({
      directory,
      payload: { ...payload, conversationId: "two" },
    }),
  ]);
  assert.equal(values(rows(), "session").length, 2);
  assert.equal((await publishSnapshot({ directory })).reused, 2);
  const addition = lines([{ ...response, step_index: 2, content: "two" }]);
  fs.appendFileSync(transcriptPath, addition);
  assert.equal((await publishSnapshot({ directory, payload })).incremental, 2);
  assert(values(rows(), "session").every((s) => s.usage.totalTokens === "900"));
  for (const row of rows().filter((r) => r.fact.kind === "session")) {
    assert.equal(row.activityTiming.outputTokens, "100");
    assert.deepEqual(
      row.conversation.map((e) => e.turnId),
      ["0", "0", "0"],
    );
  }
  fs.appendFileSync(transcriptPath, '{"type":');
  await publishSnapshot({ directory, payload });
  assert(values(rows(), "session").every((s) => s.partial));
  fs.writeFileSync(
    transcriptPath,
    lines([{ ...question, content: "rewritten question" }, response]),
  );
  await publishSnapshot({ directory, payload });
  assert(
    values(rows(), "session").every((s) => s.title === "rewritten question"),
  );
  await publishSnapshot({ directory, payload, metadataOnly: true });
  assert(
    !/question|sensitive input|reply/.test(
      read("facts.jsonl") + read("sessions-index.json"),
    ),
  );
  assert.equal(values(rows(), "response").length, 2);
});

test("The 64-session history limit does not invalidate retained session usage", async (t) => {
  const { directory, transcriptPath, payload, read, rows } = fixture(t);
  fs.mkdirSync(directory, { mode: 0o700 });
  fs.writeFileSync(transcriptPath, lines([question, response]));
  const index = { version: 1, sessions: {} };
  for (let n = 0; n < 64; n++) {
    const timestamp = new Date(Date.parse(now) + n).toISOString();
    applyHookEvent(
      index,
      { ...payload, conversationId: "session" + n },
      timestamp,
    );
  }
  fs.writeFileSync(
    path.join(directory, "sessions-index.json"),
    JSON.stringify(index),
    { mode: 0o600 },
  );
  await publishSnapshot({
    directory,
    payload,
    observedAt: "2026-12-12T00:01:00Z",
  });
  const sessions = values(rows(), "session");
  assert.equal(sessions.length, 64);
  assert(!sessions.some((session) => session.nativeId === "session0"));
  assert(
    sessions.every(
      (session) => !session.partial && session.usage.totalTokens === "450",
    ),
  );
  const status = JSON.parse(read("status.json"));
  assert.equal(status.historyTruncated, true);
  assert.equal(status.partialSessions, 0);
});

test("Opt-in status-line export excludes raw account, prompts, tasks, roles and credentials", (t) => {
  const { directory, root, read } = fixture(t);
  const data = {
    quota: {
      gemini: {
        remaining_fraction: 0.77,
        reset_time: "2027-01-01T00:00:00Z",
        email: "private",
      },
      weekly: { remaining_amount: 0, disabled: true },
      "private@address": { remaining_fraction: 0.2 },
    },
    conversation_id: "private",
    email: "private",
    subagents: [
      { role: "private", status: "running" },
      { status: "completed" },
    ],
    context_window: {
      context_window_size: 1000,
      current_usage: {},
      used_percentage: 6.9125000000000005,
    },
    task_count: 3,
    tool_confirmation_pending: true,
    cost: { total_usd: 1.25 },
  };
  const stdout = execFileSync(
    "/bin/sh",
    [path.join(bridge, "run-hook.sh"), "--status-line"],
    {
      cwd: root,
      env: {
        HOME: root,
        PATH: path.dirname(process.execPath) + ":/usr/bin:/bin",
        WORKSHA_ANTIGRAVITY_EXPORT_DIR: directory,
      },
      input: JSON.stringify(data),
      encoding: "utf8",
    },
  );
  assert.equal(stdout, "Worksha · 上下文 6.91%\n");
  const sample = JSON.parse(read("cli-status.json"));
  assert.ok(!Object.hasOwn(sample, "quota"));
  assert.ok(!fs.existsSync(path.join(directory, "cli-quota.json")));
  const withQuota = statusLineSample(data, 100, true);
  assert.deepEqual(withQuota.quota, [
    {
      id: "gemini",
      remaining: 0.77,
      reset: "2027-01-01T00:00:00.000Z",
      amount: null,
      disabled: false,
    },
    { id: "weekly", remaining: null, reset: null, amount: 0, disabled: true },
  ]);
  assert.ok(!JSON.stringify(withQuota).includes("private"));
  assert.equal(
    statusLineSample(
      { quota: { daily: { reset_in_seconds: 60 } } },
      Date.UTC(2026, 0, 1),
      true,
    ).quota[0].reset,
    "2026-01-01T00:01:00.000Z",
  );
  execFileSync(
    "/bin/sh",
    [path.join(bridge, "run-hook.sh"), "--status-line", "--quota"],
    {
      cwd: root,
      input: JSON.stringify(data),
      env: {
        HOME: root,
        PATH: path.dirname(process.execPath) + ":/usr/bin:/bin",
        WORKSHA_ANTIGRAVITY_EXPORT_DIR: directory,
      },
    },
  );
  const exported = JSON.parse(read("cli-quota.json"));
  assert.deepEqual(exported, {
    observedAtMs: JSON.parse(read("cli-status.json")).observedAtMs,
    buckets: withQuota.quota,
  });
  assert.equal(
    fs.statSync(path.join(directory, "cli-quota.json")).mode & 0o777,
    0o600,
  );
  assert(!read("cli-status.json").includes("private"));
  assert.equal(sample.usedPercent, data.context_window.used_percentage);
  assert.equal(sample.runningAgents, 1);
  assert.equal(sample.completedAgents, 1);
  assert.equal(sample.backgroundTasks, 3);
  assert.equal(sample.confirmationPending, true);
  assert.equal(sample.estimatedUsd, 1.25);
  assert.equal(
    statusLineSample({ context_window: { context_window_size: 0 } })
      .usedPercent,
    null,
  );
  assert(!fs.existsSync(path.join(directory, "facts.jsonl")));
});
