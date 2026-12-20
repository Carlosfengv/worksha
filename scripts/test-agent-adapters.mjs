// Offline by default. The opt-in online suite uses isolated, managed CLI
// copies and only executes --version, never a model call.
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { randomUUID } from "node:crypto";
import { once } from "node:events";
import fs from "node:fs";
import path from "node:path";
import { createInterface } from "node:readline";
import { zstdCompressSync } from "node:zlib";
import { setTimeout as wait } from "node:timers/promises";

const scratch = process.env.LOCAL_AGENT_TEST_SCRATCH;
assert.ok(scratch, "Run pnpm test:agent-adapters");
const root = fs.realpathSync(fs.mkdtempSync(path.join(scratch, "agents-")));
const home = path.join(root, "home");
const sourceHome = path.join(root, "source");
fs.mkdirSync(sourceHome, { mode: 0o700 });
const binary = path.join(root, "local-agent-service");
fs.copyFileSync(
  path.resolve(
    process.env.PLUGIN_TEST_BINARY ?? "target/debug/local-agent-service",
  ),
  binary,
);
const token = randomUUID();
let child, exited, base;

function write(relative, contents, directory = sourceHome) {
  const file = path.join(directory, relative);
  fs.mkdirSync(path.dirname(file), { recursive: true, mode: 0o700 });
  fs.writeFileSync(file, contents, { mode: 0o600 });
  return file;
}
function cli(node, command, name, version) {
  const root = ".nvm/versions/node/" + node;
  const pkg = root + "/lib/node_modules/" + name;
  write(pkg + "/package.json", JSON.stringify({ name, version }), home);
  const script = write(pkg + "/cli.js", "#!/bin/sh\nexit 73\n", home);
  fs.chmodSync(script, 0o700);
  fs.mkdirSync(path.join(home, root, "bin"), { recursive: true });
  fs.symlinkSync(script, path.join(home, root, "bin", command));
}
cli("v22.1.0", "claude", "@anthropic-ai/claude-code", "1.0.58");
cli("v24.1.0", "claude", "@anthropic-ai/claude-code", "2.1.34-rc.1");
cli("v22.1.0", "opencode", "opencode-ai", "1.18.13");
const app = "Applications/OpenCode.app";
const embedded = app + "/Contents/Resources/opencode-cli";
write(
  app + "/Contents/Info.plist",
  '<plist version="1.0"><dict><key>CFBundleShortVersionString</key><string>2.4.5</string></dict></plist>',
  home,
);
write(embedded + ".version", "2.4.1", home);
fs.chmodSync(write(embedded, "#!/bin/sh\nexit 73\n", home), 0o700);

async function start() {
  child = spawn(binary, ["--data-dir", path.join(root, "worksha")], {
    env: {
      PATH: "/usr/bin:/bin",
      HOME: home,
      TMPDIR: root,
      LOCAL_AGENT_SOURCE_HOME: sourceHome,
      LOCAL_AGENT_TEST_MEMORY_VAULT: "1",
      LOCAL_AGENT_TEST_IDLE_AGENTS: "1",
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
      signal: AbortSignal.timeout(20000),
    }),
    exited.then(() => {
      throw Error(stderr);
    }),
  ]);
  base = "http://127.0.0.1:" + JSON.parse(line).port;
}

async function api(route, body, ok = true, allowStale = false) {
  const res = await fetch(base + route, {
    method: body === undefined ? "GET" : "POST",
    headers: {
      authorization: "Bearer " + token,
      "content-type": "application/json",
    },
    body: JSON.stringify(body),
    signal: AbortSignal.timeout(35000),
  });
  const value = await res.json();
  if (allowStale && !res.ok && value.code === "stale_snapshot") return null;
  assert.equal(res.ok, ok, route + " " + JSON.stringify(value).slice(0, 420));
  return value;
}

async function stop() {
  await api("/api/runtime/shutdown", {});
  assert.equal((await exited)[0], 0);
}
const connect = "/api/plugin-sources/connect-native";
const status = async (q) =>
  (await api("/api/plugin-sources")).items.find(
    (s) => s.manifest.id === q.pluginId,
  );
async function install(resource) {
  const review = await api("/api/plugin-sources/inspect", {
    path: path.resolve("src-tauri/resources", resource),
  });
  await api("/api/plugin-sources/install", {
    packageRef: review.packageRef,
    digest: review.digest,
    approvePublisher: true,
    expectedSigningKey: review.signingKey,
  });
  return { pluginId: review.manifest.id, digest: review.digest };
}
async function sessions(q, allowStale = false) {
  const id =
    q.pluginId + (q.pluginId.endsWith("desktop") ? ":desktop" : ":antigravity");
  return api(
    "/api/domain/sessions",
    {
      scope: { kind: "external", sourceIds: [id] },
      filter: { query: null, productId: null, days: null },
      snapshotToken: null,
      cursor: null,
    },
    true,
    allowStale,
  );
}
async function conversation(page) {
  const reply = await api("/api/domain/conversation", {
    sessionId: page.items[0].record.id,
    snapshotToken: page.snapshotToken,
    cursor: null,
    anchor: null,
  });
  return reply.conversation.events;
}
const line = (value) => JSON.stringify(value) + "\n";
const head = line({
  type: "session",
  version: 4,
  id: "one",
  createdAt: 1700000000000,
  cwd: "/owned/work",
});
const user = line({
  type: "user/message",
  seq: 1,
  time: 1700000000123,
  data: {
    content: [{ type: "text", text: "原生 DSH 会话" }],
    source: { kind: "user" },
  },
});
const reply = line({
  type: "assistant/message",
  seq: 2,
  time: 1700000000234,
  data: {
    message: { source: { model: "model-a" }, content: "DSH reply" },
    usage: { inputTokens: 5, cacheReadTokens: 4, outputTokens: 6 },
  },
});
const session = ".dsh/sessions/project/one/";
const transcript = (client) =>
  ".gemini/" +
  client +
  "/brain/shared/.system_generated/logs/transcript_full.jsonl";
const inventory = async (agent = "claude") =>
  (await api("/api/agents/installations")).groups.find(
    (g) => g.agentId === agent,
  );
async function testAdapters() {
  const group = await inventory();
  assert.ok(group.releases.every((feed) => feed.checkedAt === null));
  const versions = "/api/agents/versions";
  const preview = {
    action: "preview",
    agentId: "opencode",
    expectedId: null,
    rollback: false,
  };
  for (const invalid of [
    { ...preview, version: "latest" },
    { ...preview, version: "1.0.0-beta.1" },
    { ...preview, version: "../1.0.0" },
    { ...preview, version: "0.2.2-beta.1", agentId: "dsh" },
    { ...preview, version: "1.5.30-nightly", agentId: "antigravity" },
    { action: "managedPath", agentId: "codex", id: "../codex" },
    { ...preview, version: "1.19.6", agentId: "codex" },
    { ...preview, version: "1.19.6", expectedId: "changed" },
    { ...preview, rollback: true, version: "1.19.6" },
    { action: "apply", agentId: "opencode", id: "unknown" },
    { action: "cancel", agentId: "opencode", id: "unknown" },
  ])
    await api(versions, invalid, false);
  assert.equal((await inventory("opencode")).operations.length, 0);
  const local = group.installations.filter((row) =>
    row.path.startsWith(home + path.sep),
  );
  assert.equal(local.length, 2);
  const first = local.find((row) => row.version === "2.1.34-rc.1");
  assert.equal(first.belowBaseline, true);
  const choose = {
    agentId: "claude",
    expectedId: null,
    installationId: first.id,
  };
  await api(
    "/api/agents/installations",
    { ...choose, installationId: "/bin/sh" },
    false,
  );
  await api("/api/agents/installations", choose);
  await api("/api/agents/installations", choose, false);
  assert.equal((await inventory()).preferredId, first.id);

  const openCode = (await inventory("opencode")).installations.filter((row) =>
    row.path.startsWith(home + path.sep),
  );
  assert.equal(openCode.length, 3);
  const standalone = openCode.find((item) => item.kind === "cli");
  const bundled = openCode.find((item) => item.kind === "bundled");
  const desktop = openCode.find((item) => item.kind === "desktop");
  assert.equal(standalone.version, "1.18.13");
  assert.equal(standalone.belowBaseline, true);
  assert.equal(desktop.version, "2.4.5");
  assert.equal(bundled.parent, desktop.path);
  assert.equal(bundled.version, "2.4.1");
  const selectOpenCode = (expectedId, installationId, ok = true) =>
    api(
      "/api/agents/installations",
      { agentId: "opencode", expectedId, installationId },
      ok,
    );
  await selectOpenCode(null, desktop.id, false);
  await selectOpenCode(null, first.id, false);
  await selectOpenCode(null, standalone.id);
  await selectOpenCode(standalone.id, bundled.id);
  assert.equal((await inventory()).preferredId, first.id);

  const dsh = await install("dsh-desktop.laplug");
  const agy = await install("antigravity.laplug");
  await api(connect, dsh, false);
  assert.equal((await status(dsh)).sourceAuthorized, false);
  write(session + "session.jsonl", head + user.replace("原生 DSH 会话", "old"));
  const dshBytes = Buffer.concat([
    zstdCompressSync(head + user),
    zstdCompressSync(reply),
  ]);
  const log = write(session + "session.v4.jsonl.zstd", dshBytes);
  for (const client of ["antigravity", "antigravity-cli"]) {
    const input = line({
      step_index: 0,
      type: "USER_INPUT",
      source: "USER_EXPLICIT",
      created_at: "2026-01-01T01:01:01Z",
      content: "context<USER_REQUEST>" + client + "</USER_REQUEST>",
    });
    const output = line({
      step_index: 1,
      type: "PLANNER_RESPONSE",
      source: "MODEL",
      created_at: "2026-01-01T01:01:02Z",
      content: "reply",
      model: "model-b",
      status: "DONE",
      input_tokens: 8,
      cache_read_tokens: 2,
      output_tokens: 3,
      tool_calls: [{ arguments: "private" }],
    });
    write(transcript(client), input + output + output);
  }
  const invalid = await fetch(base + connect, {
    method: "POST",
    headers: {
      authorization: "Bearer " + token,
      "content-type": "application/json",
    },
    body: JSON.stringify({ ...dsh, path: "/tmp" }),
  });
  assert.equal(invalid.status, 422);
  await api(connect, { ...dsh, digest: agy.digest }, false);

  // Granting a single legacy export file never grants its native directory.
  const legacy = write(
    "exports/old.jsonl",
    line({ snapshot: "old", records: 0 }) + line({ commit: "old" }),
  );
  await api("/api/plugin-sources/state", { package: dsh, action: "enable" });
  await api("/api/plugin-sources/source", { package: dsh, path: legacy });
  await api("/api/plugin-sources/refresh", dsh);
  const oldStatus = await status(dsh);
  assert.equal(oldStatus.sourceLabel, legacy);
  assert.equal(oldStatus.nativeHistory ?? false, false);
  assert.equal(oldStatus.factSummary.sessions.records, "0");

  // Opting into a custom facts file does not authorize the default status directory.
  const bridgeDir = path.join(
    sourceHome,
    ".local/share/local-agent/antigravity",
  );
  fs.mkdirSync(bridgeDir, { recursive: true, mode: 0o700 });
  fs.chmodSync(bridgeDir, 0o700);
  fs.writeFileSync(
    path.join(bridgeDir, "cli-quota.json"),
    JSON.stringify({
      observedAtMs: Date.now(),
      buckets: [{ id: "private", remaining: 0.5, disabled: false }],
    }),
    { mode: 0o600 },
  );
  await api("/api/plugin-sources/state", { package: agy, action: "enable" });
  const custom = write(
    "exports/custom.jsonl",
    line({ snapshot: "custom", records: 0 }) + line({ commit: "custom" }),
  );
  await api("/api/plugin-sources/source", { package: agy, path: custom });
  const cliAccount = async () =>
    (await api("/api/accounts")).accounts.find(
      (a) => a.id === "native-antigravity",
    );
  const scoped = await cliAccount();
  assert.equal(scoped.snapshot, null);
  await api("/api/agents/antigravity/cli", { kind: "status" }, false);
  for (const q of [dsh, agy]) {
    await api(connect, q);
    const item = await status(q);
    assert.equal(item.nativeHistory, true);
    assert.equal(item.unifiedAuthorized, true);
    assert.equal(item.grokConnected ?? false, false);
    assert.equal(item.freshness, "current");
  }
  assert.equal(await cliAccount(), undefined);
  for (const kind of ["access", "status", "quota", "history"]) {
    await api("/api/agents/antigravity/cli", { kind }, false);
  }
  await api(
    "/api/accounts/native-antigravity/refresh",
    { expectedRevision: scoped.sourceRevision },
    false,
  );
  const ds = await sessions(dsh);
  assert.equal(ds.items.length, 1);
  assert.equal(ds.items[0].record.title, "原生 DSH 会话");
  assert.deepEqual(
    (await conversation(ds)).map((e) => e.text),
    ["原生 DSH 会话", "DSH reply"],
  );
  const ag = await sessions(agy);
  assert.deepEqual(ag.items.map((s) => s.record.title).sort(), [
    "antigravity",
    "antigravity-cli",
  ]);
  assert.equal(new Set(ag.items.flatMap((s) => s.record.productIds)).size, 2);
  const messages = await conversation(ag);
  assert.equal(messages.length, 2);
  assert.ok(!JSON.stringify(messages).includes("private"));
  assert.equal(messages[1].usage.inputTokens, "10");
  const appended = zstdCompressSync(
    line({
      type: "session/title",
      seq: 3,
      time: 1700000000333,
      data: { title: "已追加的标题" },
    }),
  );
  fs.appendFileSync(log, appended);
  // The old snapshot is invalid while the watcher rebuilds the new one.
  for (let i = 0; i < 60; i++) {
    if ((await sessions(dsh, true))?.items[0]?.record.title === "已追加的标题")
      break;
    await wait(250);
  }
  assert.equal((await sessions(dsh)).items[0].record.title, "已追加的标题");
  await stop();
  await start();
  assert.equal((await inventory()).preferredId, first.id);
  assert.equal((await inventory("opencode")).preferredId, bundled.id);
  await selectOpenCode(bundled.id, null);
  // Restoring grants and rebuilding projections both happen after the service starts.
  for (const [q, expected] of [
    [dsh, 1],
    [agy, 2],
  ]) {
    const deadline = Date.now() + 90000;
    for (;;) {
      const item = await status(q);
      const restored =
        item?.nativeHistory === true && item.freshness === "current";
      const count = restored
        ? ((await sessions(q, true))?.items.length ?? 0)
        : 0;
      if (restored && count === expected) {
        console.log(q.pluginId, "restored", item.freshness, count);
        break;
      }
      assert.ok(
        Date.now() < deadline,
        q.pluginId +
          " restore: " +
          (item?.freshness ?? "missing") +
          ", native history " +
          String(item?.nativeHistory) +
          ", sessions " +
          count +
          "/" +
          expected,
      );
      await wait(500);
    }
  }
  for (const q of [dsh, agy]) {
    await api("/api/plugin-sources/state", {
      package: q,
      action: "revoke-grants",
    });
    assert.equal((await status(q)).sourceAuthorized, false);
  }
  await stop();
  await start();
  assert.equal((await status(dsh)).sourceAuthorized, false);
  assert.equal((await status(agy)).sourceAuthorized, false);
  fs.chmodSync(first.target, 0o600);
  const changed = await inventory();
  assert.ok(
    changed.installations.some(
      (row) =>
        row.target === first.target && !row.executable && !row.selectable,
    ),
  );
  await api(
    "/api/agents/installations",
    { ...choose, expectedId: first.id },
    false,
  );
  await api("/api/agents/installations", {
    ...choose,
    expectedId: first.id,
    installationId: null,
  });
  assert.equal((await inventory()).preferredId, null);
  assert.deepEqual(fs.readFileSync(log), Buffer.concat([dshBytes, appended]));
  assert.equal(
    fs.readFileSync(legacy, "utf8"),
    line({ snapshot: "old", records: 0 }) + line({ commit: "old" }),
  );
  assert.ok(
    !fs.existsSync(
      path.join(sourceHome, ".local/share/local-agent/dsh-desktop/facts.jsonl"),
    ),
  );
  assert.ok(
    !fs.existsSync(
      path.join(sourceHome, ".gemini/config/plugins/worksha-readonly-bridge"),
    ),
  );
  console.log("已验证多版本选择、原生会话与对话、受限路径、重启恢复及撤权。");
}

try {
  await start();
  if (process.argv.includes("--vendor-versions")) {
    const { testVendors } = await import("./test-agent-versions.mjs");
    await testVendors({ api, inventory, root, start, stop });
  } else if (process.argv.includes("--online-versions")) {
    const { testVersions } = await import("./test-agent-versions.mjs");
    await testVersions({ api, inventory, root, start, stop });
  } else {
    await testAdapters();
  }
  await stop();
} finally {
  if (child && child.exitCode === null) {
    child.kill("SIGTERM");
    await exited.catch(() => {});
  }
}
