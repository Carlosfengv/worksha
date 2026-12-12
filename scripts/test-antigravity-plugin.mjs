import assert from "node:assert/strict";
import { execFileSync, spawn } from "node:child_process";
import { randomUUID } from "node:crypto";
import { once } from "node:events";
import fs from "node:fs";
import fsp from "node:fs/promises";
import os from "node:os";
import path from "node:path";
import { createInterface } from "node:readline";
import { applyHookEvent } from "../sdk/plugins/examples/antigravity/bridge/hook.mjs";
import {
  detectProductId,
  normalizeSession,
  PRODUCTS,
  usageFromStep,
} from "../sdk/plugins/examples/antigravity/bridge/normalize.mjs";

const bridgeRoot = path.resolve("sdk/plugins/examples/antigravity/bridge");
const hookScript = path.join(bridgeRoot, "hook.mjs");
const bundleFile = path.resolve("src-tauri/resources/antigravity.laplug");
const dshBundleFile = path.resolve("src-tauri/resources/dsh-desktop.laplug");
const bundledSources = JSON.parse(
  fs.readFileSync("sdk/plugins/bundled-sources.json", "utf8"),
);

// 0. Bundled .laplug must be world-readable (0644) so root-owned macOS .pkg installs
// remain readable by non-root local-agent-service processes and codesign checks.
assert.equal(
  fs.statSync(bundleFile).mode & 0o444,
  0o444,
  "antigravity.laplug must be world-readable (0644)",
);

// 1. Verify Antigravity native plugin structure compliance.
{
  const pluginManifest = JSON.parse(
    fs.readFileSync(path.join(bridgeRoot, "plugin.json"), "utf8"),
  );
  assert.equal(pluginManifest.name, "worksha-readonly-bridge");
  // Antigravity native plugins MUST place hooks.json directly at plugin root.
  const hooks = JSON.parse(
    fs.readFileSync(path.join(bridgeRoot, "hooks.json"), "utf8"),
  );
  const spec = hooks["worksha-readonly-bridge"];
  assert.equal(
    spec.PreToolUse,
    undefined,
    "read-only bridge must not register PreToolUse hook that can gate tool calls",
  );
  for (const event of [
    "SessionStart",
    "PreInvocation",
    "PostInvocation",
    "PostToolUse",
    "Stop",
  ]) {
    assert.ok(Array.isArray(spec[event]), `missing hook event ${event}`);
  }
  assert.equal(spec.PostToolUse[0].matcher, "*");
  assert.ok(fs.existsSync(path.join(bridgeRoot, "run-hook.sh")));
  assert.ok(
    fs.existsSync(
      path.join(bridgeRoot, "skills/worksha-observability/SKILL.md"),
    ),
  );
  console.log("通过：Antigravity 原生插件结构与根目录 hooks.json 规范检查");
}

// 2. Unit tests for product attribution, usage invariants, and redaction.
{
  assert.equal(
    detectProductId(
      "/Users/u/.gemini/antigravity/brain/c1/.system_generated/logs/transcript.jsonl",
    ),
    PRODUCTS.app,
  );
  assert.equal(
    detectProductId(
      "/Users/u/.gemini/antigravity-cli/brain/c2/.system_generated/logs/transcript.jsonl",
    ),
    PRODUCTS.cli,
  );
  assert.equal(
    detectProductId(
      "/Users/u/.gemini/antigravity-ide/brain/c3/.system_generated/logs/transcript.jsonl",
    ),
    PRODUCTS.ide,
  );
  assert.equal(detectProductId("/tmp/other/transcript.jsonl"), null);

  // Antigravity separates uncached input_tokens and cache_read_tokens.
  const usage = usageFromStep({
    input_tokens: 3047,
    cache_read_tokens: 135002,
    output_tokens: 6835,
  });
  assert.deepEqual(usage, {
    inputTokens: "138049",
    cachedInputTokens: "135002",
    cacheWriteInputTokens: null,
    outputTokens: "6835",
    reasoningOutputTokens: null,
    totalTokens: "144884",
  });

  const calls = ["plan", "failed", "ok"].map((id) => ({
    id,
    name: "write_to_file",
    args: { TargetFile: `/owned/${id}.md` },
  }));
  const plan = {
    type: "PLANNER_RESPONSE",
    status: "DONE",
    step_index: 1,
    tool_calls: calls,
  };
  const success = {
    type: "TOOL_RESULT",
    tool_call_id: "ok",
    success: true,
    created_at: "2026-12-10T15:00:02Z",
  };
  const replay = normalizeSession(
    {
      conversationId: "cli-receipts",
      transcriptPath: "/agent/antigravity-cli/logs",
      projectPath: "/owned",
    },
    [
      plan,
      { ...success, tool_call_id: "failed", success: false },
      success,
      success,
    ]
      .map((step) => JSON.stringify(step))
      .join("\n"),
    "2026-12-10T15:01:00Z",
  );
  assert.deepEqual(
    replay
      .filter((row) => row.fact.kind === "write")
      .map((row) => row.fact.value.relativePath),
    ["ok.md"],
  );
  assert.deepEqual(
    replay.find((row) => row.fact.kind === "session").fact.value.productIds,
    [PRODUCTS.cli],
  );
  function writeRows(content, withId, extra = {}) {
    const request = { ...calls[2], id: withId ? "ok" : undefined };
    const result = withId
      ? success
      : { type: "GENERIC", status: "DONE", created_at: success.created_at };
    return normalizeSession(
      { conversationId: "receipts", projectPath: "/owned" },
      [
        { ...plan, tool_calls: [request] },
        { ...result, content, ...extra },
      ]
        .map((step) => JSON.stringify(step))
        .join("\n"),
      success.created_at,
    ).filter((row) => row.fact.kind === "write");
  }
  for (const withId of [false, true]) {
    for (const content of [
      "Created file /owned/other.md",
      "Wrote /owned/ok.md copy",
      "File updated successfully at: /owned/other.md",
      "Made 0 replacements in /owned/ok.md",
      "Made 0 replacements",
      "Applied 0 edits (exact) in /owned/ok.md",
      "Created file /owned/ok.md\nError: operation failed",
      "Permission denied",
    ]) {
      assert.deepEqual(writeRows(content, withId), [], content);
    }
    const [row] = writeRows("Created file /owned/ok.md", withId);
    assert.equal(row.fact.value.relativePath, "ok.md");
    assert.equal(Boolean(row.writeReceipt), withId);
  }
  assert.deepEqual(writeRows("Created file", false), []);
  assert.deepEqual(
    writeRows("Created file /owned/ok.md", true, {
      result: { path: "/owned/other.md" },
    }),
    [],
  );
  assert.equal(
    writeRows("Made 2 replacements in /owned/ok.md", true)[0].writeReceipt
      .version,
    1,
  );
  const postTool = (toolCall, output) =>
    applyHookEvent(
      { sessions: {} },
      {
        conversationId: "hook",
        cwd: "/owned",
        hookEventName: "PostToolUse",
        stepIdx: 3,
        toolCall,
        toolResult: { success: true, output },
      },
      success.created_at,
    ).sessions.hook.writeReceipts;
  assert.equal(
    postTool({ ...calls[2], id: undefined }, "Created file /owned/ok.md"),
    undefined,
  );
  assert.equal(postTool(calls[2], "Created file /owned/other.md")[0].ok, false);
  assert.equal(
    postTool(calls[2], "Made 0 replacements in /owned/ok.md")[0].ok,
    false,
  );
  assert.equal(postTool(calls[2], "Created file /owned/ok.md")[0].ok, true);
  for (const [paths, expected] of [
    [{ transcriptPath: "/owned/unknown" }, []],
    [
      {
        transcriptPath: "/owned/antigravity",
        artifactDirectoryPath: "/owned/antigravity-cli",
      },
      [PRODUCTS.app, PRODUCTS.cli],
    ],
  ]) {
    const session = normalizeSession(
      { conversationId: "identity", ...paths },
      JSON.stringify(plan),
      "2026-12-10T15:01:00Z",
    ).find((row) => row.fact.kind === "session").fact.value;
    assert.deepEqual(session.productIds, expected);
    assert.equal(session.unknownClient, !expected.length);
  }
  const transcript = [
    {
      step_index: 0,
      source: "USER_EXPLICIT",
      type: "USER_INPUT",
      status: "DONE",
      created_at: "2026-12-10T15:00:00Z",
      content:
        "<USER_REQUEST>\n分析 Antigravity 插件\n</USER_REQUEST>\n<ADDITIONAL_METADATA>\nignored\n</ADDITIONAL_METADATA>",
    },
    {
      step_index: 1,
      source: "MODEL",
      type: "PLANNER_RESPONSE",
      status: "DONE",
      created_at: "2026-12-10T15:00:01Z",
      model: "gemini-4-neon-high",
      input_tokens: 100,
      cache_read_tokens: 500,
      output_tokens: 50,
      content: "已完成分析。",
      tool_calls: [
        {
          name: "call_mcp_tool",
          args: {
            ServerName: '"demo-server"',
            ToolName: '"list_items"',
            Arguments: '{"secret":"private-arg-value"}',
          },
        },
      ],
    },
  ]
    .map((line) => JSON.stringify(line))
    .join("\n");

  const facts = normalizeSession(
    {
      conversationId: "conv-app-1",
      transcriptPath:
        "/Users/u/.gemini/antigravity/brain/conv-app-1/.system_generated/logs/transcript.jsonl",
      workspacePaths: ["/owned/workspace"],
      phase: "idle",
      lastDurationMs: 1200,
    },
    transcript,
    "2026-12-10T15:00:05Z",
  );
  const serialized = JSON.stringify(facts);
  assert(!serialized.includes("private-arg-value"), "must not leak tool args");
  const session = facts.find((r) => r.fact.kind === "session");
  assert.equal(session.fact.value.title, "分析 Antigravity 插件");
  assert.deepEqual(session.fact.value.productIds, [PRODUCTS.app]);
  assert.equal(session.fact.value.unknownClient, false);
  assert.equal(session.fact.value.usage.inputTokens, "600");
  assert.equal(session.fact.value.usage.cachedInputTokens, "500");
  assert.equal(session.fact.value.usage.outputTokens, "50");
  assert.equal(session.fact.value.usage.totalTokens, "650");
  assert.equal(session.conversation.length, 2);
  assert.equal(facts.filter((r) => r.fact.kind === "mcp-catalog").length, 1);
  assert.equal(facts.filter((r) => r.fact.kind === "mcp-execution").length, 1);
  assert.equal(
    facts.find((r) => r.fact.kind === "activity").fact.value.durationMs,
    "1200",
  );
  console.log("通过：Antigravity transcript 规范化、产品归属与脱敏单测");
}

// 3. Hook subprocess lifecycle + stable inode + fail-open behavior + real service E2E.
const root = fs.realpathSync(
  fs.mkdtempSync(path.join(os.tmpdir(), "worksha-antigravity-plugin-")),
);
const exportDir = path.join(root, "export");
const fakeHome = path.join(root, "home");
const dataDir = path.join(root, "data");
fs.mkdirSync(fakeHome, { recursive: true });

const appTranscript = path.join(
  fakeHome,
  ".gemini/antigravity/brain/conv-e2e-app/.system_generated/logs/transcript.jsonl",
);
const cliTranscript = path.join(
  fakeHome,
  ".gemini/antigravity-cli/brain/conv-e2e-cli/.system_generated/logs/transcript.jsonl",
);
fs.mkdirSync(path.dirname(appTranscript), { recursive: true });
fs.mkdirSync(path.dirname(cliTranscript), { recursive: true });

fs.writeFileSync(
  appTranscript,
  [
    {
      step_index: 0,
      source: "USER_EXPLICIT",
      type: "USER_INPUT",
      status: "DONE",
      created_at: "2026-12-10T15:10:00Z",
      content: "<USER_REQUEST>\n检查工作区状态\n</USER_REQUEST>",
    },
    {
      step_index: 1,
      source: "MODEL",
      type: "PLANNER_RESPONSE",
      status: "DONE",
      created_at: "2026-12-10T15:10:02Z",
      model: "gemini-4-neon-high",
      input_tokens: 200,
      cache_read_tokens: 800,
      output_tokens: 90,
      content: "工作区状态正常。",
    },
  ]
    .map((row) => JSON.stringify(row))
    .join("\n") + "\n",
);
fs.writeFileSync(
  cliTranscript,
  [
    {
      step_index: 0,
      source: "USER_EXPLICIT",
      type: "USER_INPUT",
      status: "DONE",
      created_at: "2026-12-10T15:11:00Z",
      content: "<USER_REQUEST>\nCLI 回归验证\n</USER_REQUEST>",
    },
    {
      step_index: 1,
      source: "MODEL",
      type: "PLANNER_RESPONSE",
      status: "DONE",
      created_at: "2026-12-10T15:11:01Z",
      model: "gemini-4-hydrogen",
      input_tokens: 120,
      cache_read_tokens: 0,
      output_tokens: 40,
      content: "CLI 验证完成。",
    },
  ]
    .map((row) => JSON.stringify(row))
    .join("\n") + "\n",
);

const runHook = (input) =>
  execFileSync(process.execPath, [hookScript], {
    cwd: bridgeRoot,
    env: { ...process.env, WORKSHA_ANTIGRAVITY_EXPORT_DIR: exportDir },
    input: typeof input === "string" ? input : JSON.stringify(input),
    encoding: "utf8",
  });

let child;
let exited;
let base;
const token = randomUUID();

async function api(route, body, status = 200) {
  const response = await fetch(base + route, {
    method: body === undefined ? "GET" : "POST",
    headers: {
      authorization: `Bearer ${token}`,
      "content-type": "application/json",
    },
    body: body === undefined ? undefined : JSON.stringify(body),
    signal: AbortSignal.timeout(35000),
  });
  const value = await response.json();
  assert.equal(response.status, status, `${route}: ${JSON.stringify(value)}`);
  return value;
}

try {
  // Run real hook sequence with camelCase protojson inputs.
  assert.equal(
    runHook({
      conversationId: "conv-e2e-app",
      workspacePaths: ["/owned/worksha"],
      transcriptPath: appTranscript,
      modelName: "gemini-4-neon-high",
      hookEventName: "SessionStart",
      cwd: "/owned/worksha",
    }),
    "{}\n",
  );
  // Verify shell wrapper runs cleanly even under minimal macOS GUI PATH.
  assert.equal(
    execFileSync("/bin/sh", ["./run-hook.sh"], {
      cwd: bridgeRoot,
      env: {
        HOME: process.env.HOME,
        PATH: "/usr/bin:/bin",
        WORKSHA_ANTIGRAVITY_EXPORT_DIR: exportDir,
      },
      input: JSON.stringify({
        conversationId: "conv-e2e-app",
        workspacePaths: ["/owned/worksha"],
        transcriptPath: appTranscript,
        modelName: "gemini-4-neon-high",
        hookEventName: "SessionStart",
        cwd: "/owned/worksha",
      }),
      encoding: "utf8",
    }),
    "{}\n",
  );
  const factsPath = path.join(exportDir, "facts.jsonl");
  const initialStat = fs.statSync(factsPath);
  assert.equal(initialStat.mode & 0o077, 0, "facts.jsonl must be 0600");

  assert.equal(
    runHook({
      conversationId: "conv-e2e-app",
      workspacePaths: ["/owned/worksha"],
      transcriptPath: appTranscript,
      modelName: "gemini-4-neon-high",
      hookEventName: "PreToolUse",
      stepIdx: 1,
      toolCall: {
        id: "toolu_mcp_1",
        name: "call_mcp_tool",
        args: {
          ServerName: "worksha-mcp",
          ToolName: "query_usage",
          Arguments: { secret: "must-not-appear" },
        },
      },
      cwd: "/owned/worksha",
    }),
    '{"decision":"allow"}\n',
  );
  assert.equal(
    runHook({
      conversationId: "conv-e2e-app",
      workspacePaths: ["/owned/worksha"],
      transcriptPath: appTranscript,
      modelName: "gemini-4-neon-high",
      hookEventName: "PostToolUse",
      stepIdx: 1,
      toolCall: {
        id: "toolu_mcp_1",
        name: "call_mcp_tool",
        args: { ServerName: "worksha-mcp", ToolName: "query_usage" },
      },
      cwd: "/owned/worksha",
    }),
    "{}\n",
  );
  assert.equal(
    runHook({
      conversationId: "conv-e2e-app",
      workspacePaths: ["/owned/worksha"],
      transcriptPath: appTranscript,
      modelName: "gemini-4-neon-high",
      hookEventName: "Stop",
      terminationReason: "NO_TOOL_CALL",
      fullyIdle: true,
      cwd: "/owned/worksha",
    }),
    "{}\n",
  );
  assert.equal(
    runHook({
      conversationId: "conv-e2e-cli",
      workspacePaths: ["/owned/worksha"],
      transcriptPath: cliTranscript,
      modelName: "gemini-4-hydrogen",
      hookEventName: "PreInvocation",
      invocationNum: 0,
      cwd: "/owned/worksha",
    }),
    "{}\n",
  );
  // Malformed stdin must fail open cleanly.
  assert.equal(runHook("{malformed-json"), "{}\n");

  const nextStat = fs.statSync(factsPath);
  assert.equal(
    nextStat.ino,
    initialStat.ino,
    "facts.jsonl inode must stay stable",
  );
  assert(
    !fs.readFileSync(factsPath, "utf8").includes("must-not-appear"),
    "hook export must not persist private tool args",
  );
  console.log(
    "通过：Antigravity hook.mjs 子进程契约、稳 inode、0600 权限与 fail-open 检查",
  );

  // End-to-end verification against the real Worksha local-agent-service binary.
  const binary = path.resolve(
    process.env.PLUGIN_TEST_BINARY ?? "target/debug/local-agent-service",
  );
  child = spawn(binary, ["--data-dir", dataDir], {
    env: {
      ...process.env,
      LOCAL_AGENT_SOURCE_HOME: fakeHome,
      LOCAL_AGENT_SERVICE_TOKEN: token,
    },
    stdio: ["ignore", "pipe", "pipe"],
  });
  exited = once(child, "exit");
  let stderr = "";
  child.stderr.on("data", (chunk) => {
    stderr += chunk;
  });
  const [line] = await Promise.race([
    once(createInterface({ input: child.stdout }), "line", {
      signal: AbortSignal.timeout(15000),
    }),
    exited.then(() => {
      throw new Error(stderr);
    }),
  ]);
  base = `http://127.0.0.1:${JSON.parse(line).port}`;

  // Install DSH first to prove Antigravity's publisher namespace does not collide
  // with net.worksha's pinned signing key.
  const dshReview = await api("/api/plugin-sources/inspect", {
    path: dshBundleFile,
  });
  await api("/api/plugin-sources/install", {
    packageRef: dshReview.packageRef,
    digest: dshReview.digest,
    approvePublisher: true,
    expectedSigningKey: dshReview.signingKey,
  });

  const review = await api("/api/plugin-sources/inspect", { path: bundleFile });
  const declared = bundledSources["net.worksha.antigravity.source"];
  assert.equal(review.manifest.id, "net.worksha.antigravity.source");
  assert.equal(review.manifest.publisher, "net.worksha.antigravity");
  assert.equal(review.digest, declared.digest);
  assert.equal(review.signingKey, declared.signingKey);

  await api("/api/plugin-sources/install", {
    packageRef: review.packageRef,
    digest: review.digest,
    approvePublisher: true,
    expectedSigningKey: review.signingKey,
  });
  await api("/api/plugin-sources/state", {
    package: { pluginId: review.manifest.id, digest: review.digest },
    action: "enable",
  });
  await api("/api/domain/source-authorize", {
    pluginId: review.manifest.id,
    digest: review.digest,
    path: factsPath,
  });
  await api("/api/domain/source-refresh", {
    pluginId: review.manifest.id,
    digest: review.digest,
  });
  const consentReview = await api("/api/domain/consent-review", {
    pluginId: review.manifest.id,
    digest: review.digest,
  });
  assert.equal(consentReview.canPersistWatch, true);
  await api("/api/domain/consent", {
    pluginId: review.manifest.id,
    digest: review.digest,
    enabled: true,
    persistMetadata: false,
    persistWatch: true,
    reviewRef: consentReview.reviewRef,
  });

  const sourceId = "net.worksha.antigravity.source:antigravity";
  const sessions = await api("/api/domain/sessions", {
    scope: { kind: "external", sourceIds: [sourceId] },
    filter: { query: null, productId: null, days: null },
    snapshotToken: null,
    cursor: null,
  });
  assert.equal(sessions.items.length, 2);
  const appSession = sessions.items.find((item) =>
    item.record.productIds.includes(PRODUCTS.app),
  );
  const cliSession = sessions.items.find((item) =>
    item.record.productIds.includes(PRODUCTS.cli),
  );
  assert.ok(appSession, "expected Antigravity App session");
  assert.ok(cliSession, "expected Antigravity CLI session");
  assert.equal(appSession.record.title, "检查工作区状态");
  assert.equal(cliSession.record.title, "CLI 回归验证");

  const conversation = await api("/api/domain/conversation", {
    sessionId: appSession.record.id,
    snapshotToken: sessions.snapshotToken,
    cursor: null,
    anchor: null,
  });
  assert.equal(conversation.conversation.events.length, 2);
  assert.equal(conversation.conversation.events[0].role, "user");
  assert.equal(conversation.conversation.events[1].role, "assistant");

  const activity = await api("/api/domain/activity", {
    scope: { kind: "external", sourceIds: [sourceId] },
    productId: null,
    sessionId: null,
    includeGateway: false,
    includeHistorical: true,
    rangeSeconds: 3600,
  });
  assert.ok(
    activity.items.some(
      (item) =>
        item.productIds.includes(PRODUCTS.cli) && item.phase === "thinking",
    ),
    "expected thinking activity for CLI session",
  );

  const mcpFacts = await api("/api/domain/facts", {
    scope: { kind: "external", sourceIds: [sourceId] },
    kind: "mcp-execution",
    projectId: null,
    sessionId: null,
    responseId: null,
    snapshotToken: null,
    cursor: null,
  });
  assert.equal(mcpFacts.items.length, 1);
  assert.equal(
    mcpFacts.items[0].value.value.toolName,
    "worksha-mcp/query_usage",
  );
  assert.equal(mcpFacts.items[0].value.value.outcome, "success");

  // Unified main Sessions & Task Flow (/api/sessions?includeGateway=true) MUST
  // seamlessly include authorized external source sessions & support Agent filtering.
  const mainSessions = await api("/api/sessions?includeGateway=true");
  assert.equal(mainSessions.total, 2);
  const mainApp = mainSessions.items.find((item) =>
    item.agentProducts.includes(PRODUCTS.app),
  );
  const mainCli = mainSessions.items.find((item) =>
    item.agentProducts.includes(PRODUCTS.cli),
  );
  assert.ok(mainApp, "expected Antigravity App session in /api/sessions");
  assert.ok(mainCli, "expected Antigravity CLI session in /api/sessions");
  assert.equal(mainApp.externalSourceId, sourceId);
  assert.equal(mainApp.primaryModel, "gemini-4-neon-high");
  assert.equal(mainApp.modelCalls, 1);
  assert.equal(mainApp.mcpCalls, 1);
  assert.equal(mainApp.usage.totalTokens, 1090);

  const filteredApp = await api(
    `/api/sessions?includeGateway=true&agent=${encodeURIComponent(PRODUCTS.app)}`,
  );
  assert.equal(filteredApp.total, 1);
  assert.equal(filteredApp.items[0].title, "检查工作区状态");
  assert.equal(filteredApp.items[0].externalSourceId, sourceId);

  console.log(
    "通过：Worksha local-agent-service 完整端到端验签、Wasm 扫描、三端会话/正文/活动/MCP 与主会话页聚合查询",
  );
  await api("/api/runtime/shutdown", {});
  assert.equal((await exited)[0], 0);
} finally {
  if (child && child.exitCode === null) {
    child.kill("SIGTERM");
    await exited?.catch(() => {});
  }
  await fsp.rm(root, { recursive: true, force: true });
}
