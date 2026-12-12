import assert from "node:assert/strict";
import { execFileSync, spawn } from "node:child_process";
import { randomUUID } from "node:crypto";
import { once } from "node:events";
import { createServer } from "node:http";
import fs from "node:fs";
import fsp from "node:fs/promises";
import os from "node:os";
import path from "node:path";
import { createInterface } from "node:readline";
import { applyHookEvent } from "../sdk/plugins/examples/antigravity/bridge/hook.mjs";
import {
  buildFramedSnapshot,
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

let receiver;
let child;
let exited;
let base;
const token = randomUUID();

async function api(
  route,
  body,
  status = 200,
  method = body === undefined ? "GET" : "POST",
) {
  const response = await fetch(base + route, {
    method,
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
  async function startService() {
    child = spawn(binary, ["--data-dir", dataDir], {
      env: {
        ...process.env,
        LOCAL_AGENT_SOURCE_HOME: fakeHome,
        LOCAL_AGENT_TEST_MEMORY_VAULT: "1",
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
  }
  await startService();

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
  // Keep the distributed DSH binding unchanged. Only the isolated copy reads this CLI source.
  const sdk = (...args) =>
    execFileSync(binary, ["--plugin-sdk", ...args], { encoding: "utf8" });
  const key = path.join(root, "fixture.key");
  sdk("keygen", key);
  async function install(folder, prepare) {
    const copy = path.join(root, randomUUID());
    fs.cpSync(path.join("sdk/plugins/examples", folder), copy, {
      recursive: true,
    });
    prepare?.(copy);
    const file = copy + ".laplug";
    sdk("pack", copy, file, key);
    const inspected = await api("/api/plugins/inspect", { path: file });
    const installed = await api("/api/plugins/install", {
      packageRef: inspected.packageRef,
      digest: inspected.digest,
      approvePublisher: true,
    });
    const plugin = {
      pluginId: installed.manifest.id,
      digest: installed.digest,
    };
    await api("/api/plugins/state", { ...plugin, action: "enable" });
    return plugin;
  }
  const platform = (route, body) => api("/api/plugins/platform/" + route, body);
  const hub = await install("deliverables-hub");
  const board = await install("session-kanban/package");
  const report = await install("source-report/package", (copy) => {
    const manifestFile = path.join(copy, "manifest.json");
    const manifest = JSON.parse(fs.readFileSync(manifestFile, "utf8"));
    manifest.publisher = "org.example.fixture";
    manifest.id = manifest.publisher + ".report";
    fs.writeFileSync(manifestFile, JSON.stringify(manifest));
    const file = path.join(copy, "contributions.json");
    const spec = JSON.parse(fs.readFileSync(file, "utf8"));
    spec.dataQueries[0].sourceId = sourceId;
    fs.writeFileSync(file, JSON.stringify(spec));
  });
  const source = { pluginId: review.manifest.id, digest: review.digest };
  const projectDir = path.join(root, "fixture-visible-project");
  fs.mkdirSync(projectDir);
  fs.writeFileSync(path.join(projectDir, "other.md"), "fixture");
  const now = new Date(Date.now() - 1000).toISOString();
  const publish = async (name, evidence = "valid", paths = {}) => {
    const rows = normalizeSession(
      {
        conversationId: "conv-e2e-cli",
        transcriptPath: cliTranscript,
        projectPath: projectDir,
        updatedAt: now,
        ...paths,
      },
      [
        {
          type: "USER_INPUT",
          source: "USER_EXPLICIT",
          status: "DONE",
          step_index: 0,
          content: "CLI 回归验证",
          created_at: now,
        },
        {
          type: "PLANNER_RESPONSE",
          status: "DONE",
          step_index: 1,
          model: "fixture",
          created_at: now,
          tool_calls: [
            {
              id: "attempt",
              name: "write_to_file",
              args: { TargetFile: path.join(projectDir, "planned.md") },
            },
            {
              id: "complete",
              name: "write_to_file",
              args: { TargetFile: path.join(projectDir, name) },
            },
          ],
        },
        {
          type: "TOOL_RESULT",
          tool_call_id: "complete",
          success: true,
          created_at: now,
        },
      ]
        .map((row) => JSON.stringify(row))
        .join("\n"),
      now,
    );
    assert.deepEqual(
      rows
        .filter((row) => row.fact.kind === "write")
        .map((row) => row.fact.value.relativePath),
      [name],
    );
    const write = rows.find((row) => row.fact.kind === "write");
    if (evidence === "absent") delete write.writeReceipt;
    if (evidence === "foreign") write.writeReceipt.result.sessionRef = "other";
    if (evidence === "failure") write.writeReceipt.result.success = false;
    if (evidence === "unrecognized") write.writeReceipt.version = 2;
    if (evidence === "mismatch")
      write.writeReceipt.result.callKey = "e".repeat(64);
    fs.writeFileSync(factsPath, buildFramedSnapshot(rows, randomUUID()));
    await api("/api/domain/source-refresh", source);
  };
  const slot = (plugin, slotOrViewId) =>
    platform("slot", { ...plugin, slotOrViewId });
  const deliveries = async () =>
    (await slot(hub, "deliverables_main")).deliverables;
  const card = async () => (await slot(board, "board")).records[0];
  const manageBoard = async (kind) =>
    platform("manage", {
      ...board,
      expectedGrantRevision: (await slot(board, "board")).grantRevision,
      operation: { kind, target: "session" },
    });
  const refreshReport = () =>
    api("/api/plugins/action", {
      ...report,
      action: { kind: "refresh", viewId: "sessions" },
    });
  const viewReport = (status = 200) =>
    api(
      "/api/plugins/view",
      { pluginId: report.pluginId, viewId: "sessions", cursor: null },
      status,
    );
  await publish("first.md");
  await api("/api/plugins/action", {
    ...report,
    action: { kind: "authorize-report" },
  });
  await refreshReport();
  assert.equal((await viewReport()).report.sources[0].sessions, "1");
  const before = await slot(board, "board");
  await platform("action", {
    ...board,
    expectedEpoch: before.epoch,
    expectedGrantRevision: before.grantRevision,
    actionId: "records.create",
    collection: "cards",
    values: {
      title: "用户独立卡片",
      session: cliSession.record.id,
      state: "待处理",
    },
  });
  await manageBoard("grant-entity");
  assert.equal((await card())._hydrated.session.title, "CLI 回归验证");
  for (const evidence of [
    "absent",
    "foreign",
    "failure",
    "unrecognized",
    "mismatch",
  ]) {
    await publish("first.md", evidence);
    const old = await deliveries();
    assert.equal(old.writeCount, 0);
    assert.equal(old.sourceReports.length, 1);
    assert.equal(old.sourceReports[0].sessionId, cliSession.record.id);
  }
  const byProduct = async (agent) =>
    (
      await platform("slot", {
        ...hub,
        slotOrViewId: "deliverables_main",
        filter: { agent },
      })
    ).deliverables;
  const sessionsFor = (agent) =>
    api(`/api/sessions?includeGateway=true&agent=${encodeURIComponent(agent)}`);
  await publish("first.md", "valid", { transcriptPath: "/synthetic/unknown" });
  const unknown = (await api("/api/sessions?includeGateway=true")).items[0];
  assert.deepEqual(unknown.agentProducts, []);
  assert.ok(!unknown.agentProductId);
  assert.match((await deliveries()).files[0].agentLabel, /未知客户端/);
  for (const agent of [PRODUCTS.cli, PRODUCTS.app]) {
    assert.equal((await sessionsFor(agent)).total, 0);
    assert.equal((await byProduct(agent)).writeCount, 0);
  }
  await publish("first.md", "valid", {
    artifactDirectoryPath: "/synthetic/antigravity",
  });
  for (const agent of [PRODUCTS.cli, PRODUCTS.app]) {
    const page = await sessionsFor(agent);
    assert.equal(page.total, 1);
    assert.deepEqual(
      new Set(page.items[0].agentProducts),
      new Set([PRODUCTS.app, PRODUCTS.cli]),
    );
    const matching = await byProduct(agent);
    assert.equal(matching.writeCount, 1);
    assert.equal(matching.files[0].sessionId, cliSession.record.id);
  }
  assert.equal((await deliveries()).writeCount, 1);
  console.log(
    "通过：未知客户端不进入已知筛选，多产品均能定位同一事件且不重复计入",
  );
  await publish("first.md");
  const first = await deliveries();
  assert.equal(first.sourceReports.length, 0);
  assert.equal(first.writeCount, 1);
  assert.equal(first.files.length, 1);
  assert.equal(first.files[0].sourceId, sourceId);
  assert.equal(first.files[0].attribution, "confirmed-write");
  assert.equal(first.files[0].sessionId, cliSession.record.id);
  assert.equal(first.files[0].path, path.join(projectDir, "first.md"));
  assert.equal(first.files[0].agentLabel, "Antigravity CLI");
  assert.equal(first.files[0].diskState, "unknown");
  await publish("other.md");
  assert.deepEqual(
    (await deliveries()).files.map((r) => r.path),
    [path.join(projectDir, "other.md")],
  );
  await publish("other.md");
  assert.equal((await deliveries()).writeCount, 1);
  const purpose = "deliverable-project";
  assert.equal((await deliveries()).files[0].diskState, "unknown");
  await platform("directory", {
    request: { ...hub, purpose },
    path: projectDir,
    expectedGrantRevision: (await slot(hub, "deliverables_main")).grantRevision,
  });
  assert.equal((await deliveries()).files[0].diskState, "exists");
  await platform("manage", {
    ...hub,
    expectedGrantRevision: (await slot(hub, "deliverables_main")).grantRevision,
    operation: { kind: "revoke-directory", purpose },
  });
  assert.equal((await deliveries()).files[0].diskState, "unknown");

  const messages = [];
  receiver = createServer(async (req, res) => {
    let data = "";
    for await (const part of req) data += part;
    messages.push(data);
    res.writeHead(200, { "content-type": "application/json" });
    res.end(
      JSON.stringify({
        choices: [{ message: { content: "模拟引擎生成的活动笔记" } }],
      }),
    );
  });
  receiver.listen(0, "127.0.0.1");
  await once(receiver, "listening");
  const targetId = "custom-" + randomUUID();
  await api(
    "/api/providers",
    {
      id: targetId,
      name: "本机模拟引擎",
      vendor: "custom",
      protocol: "chat-completions",
      endpoint: "http://127.0.0.1:" + receiver.address().port,
      model: "fixture",
      models: ["fixture"],
      configured: true,
      credentialRef: null,
      credentialLabel: null,
      revision: 0,
      category: "local",
    },
    200,
    "PUT",
  );
  const journal = await install("activity-journal");
  const notes = () => slot(journal, "notes");
  const configure = async (operation) =>
    platform("manage", {
      ...journal,
      expectedGrantRevision: (await notes()).grantRevision,
      operation,
    });
  await configure({
    kind: "configure-journal",
    cadence: "manual",
    targetKind: "provider",
    targetId,
  });
  assert.equal((await notes()).journal.sendAuthorized, false);
  await configure({
    kind: "authorize-journal",
    reviewRef: (await notes()).journal.sendReview,
    diagnostics: false,
    excerpts: false,
  });
  const runNote = () => configure({ kind: "run-journal", cadence: "1h" });
  const initialNote = await runNote();
  assert.equal(initialNote.notes[0].requestCount, 0);
  assert.equal(initialNote.notes[0].sessionCount, 1);
  assert.equal(messages.length, 1);
  assert.ok(messages[0].includes("fixture-visible-project"));
  const projects = await api("/api/domain/facts", {
    scope: { kind: "external", sourceIds: [sourceId] },
    kind: "project",
  });
  const visibility = { sourceId, projectId: projects.items[0].id };
  await api("/api/domain/project-visibility", { ...visibility, hidden: true });
  assert.equal((await deliveries()).sourceReports.length, 0);
  assert.equal((await deliveries()).writeCount, 0);
  const hidden = await api("/api/sessions?includeGateway=true");
  assert.equal(hidden.total, 1);
  await runNote();
  assert.equal(messages.length, 2);
  assert.ok(!messages[1].includes("fixture-visible-project"));
  assert.ok(messages[1].includes("CLI 回归验证"));
  for (const name of ["projectPath", "projectName", "projectId", "projectRoot"])
    assert.ok(!hidden.items[0][name]);
  assert.equal((await card())._hydrated.session.title, "CLI 回归验证");
  await refreshReport();
  assert.equal((await viewReport()).report.sources[0].sessions, "1");
  await api("/api/domain/project-visibility", { ...visibility, hidden: false });
  await manageBoard("revoke-entity");
  assert.ok(!JSON.stringify(await card()).includes("CLI 回归验证"));
  assert.ok(JSON.stringify(await card()).includes("用户独立卡片"));
  assert.equal((await deliveries()).writeCount, 1);
  await manageBoard("grant-entity");
  assert.equal((await card())._hydrated.session.title, "CLI 回归验证");
  await api("/api/domain/consent", {
    ...source,
    enabled: false,
    persistMetadata: false,
    persistWatch: false,
    reviewRef: "",
  });
  await viewReport(403);
  const retired = (await notes()).journal;
  assert.equal(retired.sendAuthorized, false);
  assert.equal(retired.noteCount, 2);
  assert.equal(messages.length, 2);
  assert.equal((await deliveries()).sourceReports.length, 0);
  assert.equal((await deliveries()).writeCount, 0);
  assert.ok(!JSON.stringify(await card()).includes("CLI 回归验证"));
  assert.ok(JSON.stringify(await card()).includes("用户独立卡片"));
  console.log(
    "通过：CLI 会话、成功回执、等量刷新、项目隐藏恢复、看板与来源双侧撤权及报表隔离",
  );
  const output = path.join(root, "journal-output");
  fs.mkdirSync(output);
  const selectOutput = async () =>
    platform("directory", {
      request: { ...journal, purpose: "journal-output" },
      path: output,
      expectedGrantRevision: (await notes()).grantRevision,
    });
  await selectOutput();
  assert.equal((await notes()).journal.storageMode, "custom-directory");
  fs.renameSync(output, output + "-original");
  fs.mkdirSync(output);
  assert.equal((await notes()).journal.needsDirectory, true);
  await configure({ kind: "reset-journal-directory" });
  assert.equal((await notes()).journal.needsDirectory, false);
  await selectOutput();
  await api("/api/plugins/state", { ...journal, action: "disable" });
  await api("/api/plugins/state", { ...journal, action: "enable" });
  await configure({
    kind: "configure-journal",
    cadence: "manual",
    targetKind: "provider",
    targetId,
  });
  await api("/api/runtime/shutdown", {});
  assert.equal((await exited)[0], 0);
  await startService();
  const generated = new Set();
  for (let i = 0; i < 2; i++) {
    const result = await runNote();
    assert.equal(result.storageMode, "app-default");
    const file = path.join(result.storagePath, result.notes[0].relativePath);
    assert.ok(fs.statSync(file).isFile());
    generated.add(file);
  }
  assert.equal(generated.size, 2);
  assert.deepEqual(fs.readdirSync(output + "-original"), []);
  assert.deepEqual(fs.readdirSync(output), []);
  assert.equal(messages.length, 2);
  await selectOutput();
  const beforeUpgrade = (await notes()).journal;
  assert.equal(beforeUpgrade.storagePath, output);
  assert.equal(beforeUpgrade.sendAuthorized, false);
  const upgraded = await install("activity-journal", (copy) => {
    const file = path.join(copy, "plugin.yaml");
    fs.writeFileSync(
      file,
      fs.readFileSync(file, "utf8").replace("version: 1.0.0", "version: 1.0.1"),
    );
  });
  assert.notEqual(upgraded.digest, journal.digest);
  const replacement = (await slot(upgraded, "notes")).journal;
  assert.equal(replacement.storageMode, "custom-directory");
  assert.equal(replacement.storagePath, output);
  assert.equal(replacement.needsDirectory, false);
  assert.equal(replacement.noteCount, 4);
  assert.equal(replacement.sendAuthorized, false);
  console.log(
    "通过：笔记目录同路径替换、明确重置、停用再启用、重启后连续生成、升级保留新目录且不恢复发送授权",
  );
  await api("/api/runtime/shutdown", {});
  assert.equal((await exited)[0], 0);
} finally {
  receiver?.close();
  if (child && child.exitCode === null) {
    child.kill("SIGTERM");
    await exited?.catch(() => {});
  }
  await fsp.rm(root, { recursive: true, force: true });
}
