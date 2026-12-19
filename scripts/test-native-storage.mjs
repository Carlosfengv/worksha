import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { randomUUID } from "node:crypto";
import { once } from "node:events";
import {
  mkdirSync,
  mkdtempSync,
  readFileSync,
  realpathSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import path from "node:path";
import { createInterface } from "node:readline";
import { setTimeout as sleep } from "node:timers/promises";

// A standalone service and a loopback ClickHouse stub. No desktop keychain,
// existing app data, network destination or native conversation is used.
const root = realpathSync(mkdtempSync(path.join(tmpdir(), "native-storage-")));
const home = path.join(root, "home");
const data = path.join(root, "data");
const archive = path.join(root, "archive");
const directory = path.join(home, ".claude/projects/fixture");
const password = randomUUID();
const route = "/api/settings/native-storage";
const requests = [];
let child;
let api;
let offline = true;
const server = createServer(async (req, res) => {
  const url = new URL(req.url, "http://127.0.0.1");
  let body = "";
  for await (const chunk of req) body += chunk;
  requests.push({
    query: url.searchParams.get("query"),
    user: req.headers["x-clickhouse-user"],
    key: req.headers["x-clickhouse-key"],
    body,
  });
  res.writeHead(offline ? 503 : 200);
  res.end();
});
// Keep the last several bulk sessions inside one UTC second. The newest
// session must win even when its path hash sorts before an older one.
const seedBase = Math.floor(Date.now() / 1000) * 1000 - 30000;
function seed(id, tokens, extra = "", offset = 0) {
  const timestamp = new Date(seedBase + offset).toISOString();
  const rows = [
    {
      type: "user",
      sessionId: id,
      uuid: "u",
      timestamp,
      cwd: home,
      message: { content: "private title " + id },
    },
    {
      type: "assistant",
      sessionId: id,
      uuid: "a",
      timestamp,
      message: {
        id: "response-" + id,
        model: "fixture-model",
        usage: { input_tokens: tokens, output_tokens: 2 },
        content: [{ type: "text", text: "secretbody-" + id + extra }],
      },
    },
  ];
  writeFileSync(
    path.join(directory, id + ".jsonl"),
    rows.map((row) => JSON.stringify(row) + "\n").join(""),
  );
}
async function start() {
  const token = randomUUID();
  child = spawn(
    process.env.LOCAL_AGENT_TEST_SERVICE_BINARY ??
      "target/debug/local-agent-service",
    ["--data-dir", data],
    {
      stdio: ["ignore", "pipe", "pipe"],
      env: {
        ...process.env,
        LOCAL_AGENT_SERVICE_TOKEN: token,
        LOCAL_AGENT_SOURCE_HOME: home,
        LOCAL_AGENT_TEST_MEMORY_VAULT: "1",
      },
    },
  );
  let stderr = "";
  child.stderr.on("data", (chunk) => {
    stderr += chunk;
  });
  const lines = createInterface({ input: child.stdout });
  const [line] = await Promise.race([
    once(lines, "line"),
    once(child, "exit").then(() => {
      throw Error(stderr || "Service exited");
    }),
    new Promise((_, reject) =>
      setTimeout(() => reject(Error("Service startup timeout")), 20000).unref(),
    ),
  ]);
  const base = "http://127.0.0.1:" + JSON.parse(line).port;
  api = async (endpoint = route, body, expected = 200) => {
    const response = await fetch(base + endpoint, {
      method: body ? "PUT" : "GET",
      headers: {
        authorization: "Bearer " + token,
        "content-type": "application/json",
      },
      body: JSON.stringify(body),
      signal: AbortSignal.timeout(15000),
    });
    const text = await response.text();
    assert.ok(!text.includes(password));
    assert.equal(response.status, expected, text);
    return JSON.parse(text);
  };
}
async function stop() {
  if (child && child.exitCode === null && child.signalCode === null) {
    const exited = once(child, "exit");
    child.kill();
    await exited;
  }
}
async function waitFor(test) {
  let status;
  for (let attempt = 0; attempt < 125; attempt++) {
    status = await api();
    assert.equal(status.error, null);
    if (test(status)) return status;
    await sleep(200);
  }
  assert.fail(JSON.stringify(status));
}
async function update(changes, extra = {}) {
  const { storeId, revision, value } = await api();
  return api(route, {
    storeId,
    revision,
    value: { ...value, ...changes },
    ...extra,
  });
}
try {
  for (const d of [directory, data, archive]) mkdirSync(d, { recursive: true });
  seed("private-one", 8);
  seed("private-two", 18);
  server.listen(0, "127.0.0.1");
  await once(server, "listening");
  await start();
  const initial = await api();
  assert.equal(initial.value.enabled, false);
  assert.equal(initial.value.maxMib, 900);
  await update(
    {
      enabled: true,
      directory: archive,
      maxMib: 16,
      localWarehouse: true,
      clickhouse: {
        url: "http://127.0.0.1:" + server.address().port,
        database: "default",
        user: "tester",
      },
    },
    { password },
  );
  const failed = await waitFor((s) => s.pending === 2 && s.syncError);
  assert.ok(failed.path.startsWith(archive + "/"));
  assert.equal(failed.credentialSaved, true);
  assert.equal(failed.daily[0].tokens, 30);
  assert.ok(failed.bytes < 16 * 1024 * 1024);
  assert.ok(
    !readFileSync(path.join(data, "native-storage-v1.json"), "utf8").includes(
      password,
    ),
  );
  assert.equal((await api("/api/sessions?query=secretbody")).total, 0);
  offline = false;
  await waitFor((s) => s.lastSync && s.pending === 0);
  assert.ok(requests.length >= 3);
  assert.ok(requests.every((r) => r.user === "tester" && r.key === password));
  const insert = requests.find((r) =>
    r.query.startsWith("INSERT INTO worksha_native_usage_v1"),
  );
  assert.ok(
    insert &&
      !/private|secretbody|fixture-dir|\/Users|\.claude/.test(insert.body),
  );
  const rows = insert.body
    .trim()
    .split("\n")
    .map((line) => JSON.parse(line));
  assert.equal(rows.length, 2);
  for (const row of rows) {
    assert.deepEqual(Object.keys(row).sort(), [
      "agent",
      "groups",
      "scope",
      "session_key",
      "version",
    ]);
    assert.match(row.session_key, /^[a-f0-9]{64}$/);
    assert.equal(JSON.parse(row.groups)[0].model, "fixture-model");
  }
  await update({ clickhouse: null, bodies: true });
  await waitFor((s) => s.count === 2 && !s.credentialSaved && s.lastScan);
  assert.equal((await api("/api/sessions?query=secretbody")).total, 2);
  await stop();
  seed("private-two", 28);
  seed("private-three", 38);
  await start();
  const restarted = await waitFor(
    (s) => s.count === 3 && s.daily[0]?.tokens === 80,
  );
  assert.equal(restarted.restored, 1);
  assert.equal((await api("/api/sessions?query=secretbody")).total, 3);
  await stop();
  // The byte budget alone must evict records even below the count ceiling.
  for (let i = 0; i < 48; i++)
    seed("bulk-" + i, 5, "xyz".repeat(20000), i * 100);
  await start();
  const limited = await waitFor(
    (s) => s.facts === 51 && s.count > 0 && s.evicted > 0,
  );
  assert.equal(limited.count + limited.evicted, 51);
  assert.ok(limited.bytes < 16 * 1024 * 1024);
  console.log("16 MiB", {
    retained: limited.count,
    evicted: limited.evicted,
    bytes: limited.bytes,
  });
  await update({ maxSessions: 1 });
  await waitFor((s) => s.count === 1 && s.evicted === 50);
  await stop();
  await start();
  const bounded = await waitFor(
    (s) => s.restored === 1 && s.lastScan && s.count === 1,
  );
  assert.equal(bounded.evicted, 50);
  assert.equal(bounded.facts, 51);

  // Another writer can change the disk config while this process still has
  // the old revision in memory. A stale rebuild must not purge the warehouse.
  const configPath = path.join(data, "native-storage-v1.json");
  const saved = readFileSync(configPath, "utf8");
  const changed = JSON.stringify({
    ...JSON.parse(saved),
    revision: bounded.revision + 1,
  });
  writeFileSync(configPath, changed);
  const rejected = await api(
    route,
    {
      storeId: bounded.storeId,
      revision: bounded.revision,
      value: bounded.value,
      rebuild: true,
    },
    400,
  );
  assert.match(rejected.message, /存储设置已更新/);
  assert.equal(readFileSync(configPath, "utf8"), changed);
  assert.equal((await api()).facts, bounded.facts);
  writeFileSync(configPath, saved);
  assert.equal((await api("/api/sessions?query=bulk-47")).total, 1);
  await api("/api/session-sources", { agentId: "claude", enabled: false });
  await waitFor((s) => s.count === 0 && s.facts === 0 && s.pending === 0);
  await update({ enabled: false, bodies: false, localWarehouse: false });
  assert.equal((await api()).value.enabled, false);
  console.log(
    "原生会话存储通过，已验证增量恢复、正文授权、配额、撤权、每日统计与 ClickHouse 模拟重试。",
  );
} finally {
  await stop();
  server.close();
  server.closeAllConnections();
  rmSync(root, { recursive: true, force: true });
}
