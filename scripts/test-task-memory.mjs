// Exercise the real sidecar with four synthetic clients and a loopback model fixture.
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { randomUUID } from "node:crypto";
import { once } from "node:events";
import {
  mkdirSync,
  mkdtempSync,
  realpathSync,
  rmSync,
  writeFileSync,
  readFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { createInterface } from "node:readline";
import { DatabaseSync } from "node:sqlite";
import { setTimeout as delay } from "node:timers/promises";

assert(process.env.LOCAL_AGENT_TEST_SCRATCH, "run via pnpm test:task-memory");
const root = realpathSync(
  mkdtempSync(path.join(tmpdir(), "worksha-memory-test-")),
);
const home = path.join(root, "home"),
  data = path.join(root, "data");
const project = path.join(home, "alpha"),
  other = path.join(home, "beta");
const claude = path.join(home, ".claude/projects/fixture");
const open = path.join(home, ".local/share/opencode");
for (const dir of [project, other, claude, open])
  mkdirSync(dir, { recursive: true });
const instant = Date.now();
for (const [i, cwd] of [project, other].entries()) {
  const id = "test-" + i;
  const messages = [
    ["user", i ? "private-project" : "请导出账单 api_key=samplecredential"],
    ["assistant", "已经完成，但还没有验证"],
    ["user", "只允许导出 CSV"],
    ["user", "[Worksha 任务交接] 之前的交接不应重新提取"],
  ].map(([role, content], n) =>
    JSON.stringify({
      type: role,
      sessionId: id,
      uuid: id + "-" + n,
      cwd,
      timestamp: new Date(instant + n).toISOString(),
      message: { id: "msg-" + n, role, content },
    }),
  );
  writeFileSync(path.join(claude, id + ".jsonl"), messages.join("\n") + "\n");
}
const original = readFileSync(path.join(claude, "test-0.jsonl"));
const db = new DatabaseSync(path.join(open, "opencode.db"));
db.exec(
  "CREATE TABLE session(id TEXT PRIMARY KEY,title TEXT,directory TEXT,version TEXT,time_created INTEGER,time_updated INTEGER); CREATE TABLE message(id TEXT PRIMARY KEY,session_id TEXT,time_created INTEGER,time_updated INTEGER,data TEXT); CREATE TABLE part(id TEXT PRIMARY KEY,message_id TEXT,session_id TEXT,time_created INTEGER,time_updated INTEGER,data TEXT)",
);
db.prepare(
  "INSERT INTO session VALUES('ses_one','Later request',?,'1.18.15',?,?)",
).run(project, instant + 10, instant + 10);
db.prepare("INSERT INTO message VALUES('msg_one','ses_one',?,?,?)").run(
  instant + 10,
  instant + 10,
  JSON.stringify({ role: "user" }),
);
db.prepare("INSERT INTO part VALUES('prt_one','msg_one','ses_one',?,?,?)").run(
  instant + 10,
  instant + 10,
  JSON.stringify({ type: "text", text: "改为 JSON，下一步测试跨日数据" }),
);
db.close();

const codex = path.join(home, ".codex/sessions/2026/12/13");
mkdirSync(codex, { recursive: true });
const timestamp = new Date(instant + 20).toISOString();
const rollout = [
  {
    type: "session_meta",
    timestamp,
    payload: { id: "offline-codex", cwd: project },
  },
  {
    type: "response_item",
    timestamp,
    payload: {
      type: "message",
      role: "user",
      content: [{ type: "input_text", text: "不要修改原始账单" }],
    },
  },
];
writeFileSync(
  path.join(codex, "rollout-offline.jsonl"),
  rollout.map((row) => JSON.stringify(row)).join("\n") + "\n",
);

const hermes = path.join(home, ".hermes");
mkdirSync(hermes);
writeFileSync(
  path.join(hermes, "config.yaml"),
  "model:\n  provider: openrouter\n  default: original\n",
);
const state = new DatabaseSync(path.join(hermes, "state.db"));
state.exec(`CREATE TABLE sessions(id TEXT PRIMARY KEY, source TEXT NOT NULL, started_at REAL NOT NULL, title TEXT, cwd TEXT, input_tokens INTEGER, output_tokens INTEGER);
  CREATE TABLE messages(id INTEGER PRIMARY KEY,session_id TEXT NOT NULL,role TEXT NOT NULL,content TEXT,timestamp REAL NOT NULL);
  CREATE INDEX idx_messages_session ON messages(session_id,timestamp);`);
state
  .prepare("INSERT INTO sessions VALUES ('h1','cli',?,'Check times',?,1,0)")
  .run((instant + 30) / 1000, project);
state
  .prepare("INSERT INTO messages VALUES (1,'h1','user','下一步检查时区边界',?)")
  .run((instant + 30) / 1000);
state.close();

let child, url, token, session;
const endpoint = "/api/task-memory";
async function start() {
  token = randomUUID();
  child = spawn(
    process.env.LOCAL_AGENT_TEST_SERVICE_BINARY ??
      "target/debug/local-agent-service",
    ["--data-dir", data],
    {
      env: {
        ...process.env,
        LOCAL_AGENT_SOURCE_HOME: home,
        LOCAL_AGENT_SERVICE_TOKEN: token,
        LOCAL_AGENT_TEST_MEMORY_VAULT: "1",
        LOCAL_AGENT_TEST_IDLE_AGENTS: "1",
      },
      stdio: ["ignore", "pipe", "inherit"],
    },
  );
  const line = await Promise.race([
    once(createInterface({ input: child.stdout }), "line", {
      signal: AbortSignal.timeout(15000),
    }),
    once(child, "exit").then(([code]) => {
      throw new Error("Service exited during startup, code " + code);
    }),
  ]);
  url = "http://127.0.0.1:" + JSON.parse(line[0]).port;
}
async function stop() {
  if (!child || child.exitCode !== null || child.signalCode !== null) return;
  const closed = once(child, "exit");
  child.kill("SIGINT");
  await closed;
}
async function api(
  route,
  body,
  expected = 200,
  method = body ? "POST" : "GET",
) {
  const res = await fetch(url + route, {
    method,
    body: JSON.stringify(body),
    headers: {
      authorization: "Bearer " + token,
      ...(session ? { "X-Local-Agent-Session": session } : {}),
      "content-type": "application/json",
    },
    signal: AbortSignal.timeout(15000),
  });
  const value = await res.json();
  assert.equal(res.status, expected, route + " " + (value.message ?? ""));
  return value;
}
const memory = (action, scope, expected) =>
  api(endpoint, { action, scope }, expected);
async function enable(active) {
  const c = await api("/api/builtin-plugins");
  await api("/api/builtin-plugins/changes", {
    operationId: randomUUID(),
    storeId: c.storeId,
    expectedRevision: c.revision,
    expectedGeneration: c.host.generation,
    composition: {
      ...c.composition,
      optedInPluginIds: active
        ? ["builtin.projects", "builtin.task-memory"]
        : ["builtin.projects"],
    },
  });
}
async function sources(count = 5) {
  await api("/api/sessions/refresh", undefined, 200, "POST");
  for (let n = 0; n < 80; n++) {
    const r = await memory({ action: "sources", query: "" });
    if (r.data.total === count) return r;
    await delay(150);
  }
  throw Error("missing fixtures");
}
async function call(config, method, params, expected = 200, headers = {}) {
  const r = await fetch(config.url, {
    method: "POST",
    headers: {
      ...config.headers,
      "content-type": "application/json",
      ...headers,
    },
    body: JSON.stringify({ jsonrpc: "2.0", id: 1, method, params }),
  });
  assert.equal(r.status, expected);
  if (expected === 200) return r.json();
  await r.body?.cancel();
}
try {
  mkdirSync(path.join(home, ".config/opencode"), { recursive: true });
  writeFileSync(path.join(home, ".config/opencode/opencode.json"), "{}\n");
  await start();
  const list = { action: "list", query: "" };
  await memory(list, undefined, 409);
  await enable(true);
  const first = await sources();
  let scope = first.scope;
  const selected = first.data.items
    .filter((s) => s.project === "alpha")
    .map((s) => s.id);
  assert.equal(selected.length, 4);
  await memory(
    { action: "preview", sessionIds: first.data.items.map((s) => s.id) },
    scope,
    400,
  );
  const {
    data: { candidates },
  } = await memory({ action: "preview", sessionIds: selected }, scope);
  assert(!JSON.stringify(candidates).includes("samplecredential"));
  assert(!JSON.stringify(candidates).includes("之前的交接"));
  assert(candidates.some((c) => c.kind === "report"));
  const entries = candidates
    .filter((c) => c.author === "用户" && !c.text.includes("CSV"))
    .map(({ key, kind, text }) => ({ key, kind, text }));
  assert.equal(entries.length, 4);
  assert.deepEqual(entries.map((e) => e.kind).sort(), [
    "constraint",
    "decision",
    "followUp",
    "goal",
  ]);
  const id = randomUUID(),
    save = {
      action: "save",
      id,
      revision: 0,
      title: "导出任务",
      sessionIds: selected,
      entries,
    };
  await memory(
    { ...save, entries: [{ ...entries[0], key: "invalid" }] },
    scope,
    409,
  );
  const report = candidates.find((c) => c.kind === "report");
  await memory(
    {
      ...save,
      entries: [{ key: report.key, kind: "decision", text: report.text }],
    },
    scope,
    400,
  );
  await memory({ ...save, entries: [entries[0], entries[0]] }, scope, 409);
  const slice = await memory(
    { action: "sources", query: "", offset: 1, limit: 1 },
    scope,
  );
  assert.equal(slice.data.total, 5);
  const refreshed = await memory({ action: "sources", query: "" }, scope);
  assert.deepEqual(slice.data.items, [refreshed.data.items[1]]);
  const ref = await memory(save, scope);
  const read = { action: "read", ...ref };
  const result = await memory(read, scope);
  assert.match(result.data.handoff, /JSON/);
  assert.match(result.data.handoff, /时区边界/);
  assert.match(result.data.handoff, /不要修改原始账单/);
  assert.deepEqual(result.data.sources.map((s) => s.agent).sort(), [
    "claude",
    "codex",
    "hermes",
    "opencode",
  ]);
  assert.doesNotMatch(
    result.data.handoff,
    /CSV|已经完成|samplecredential|private-project/,
  );
  assert.equal(
    (await memory({ ...list, query: "账单" }, scope)).data.items.length,
    1,
  );
  const share = async () =>
    (await api(endpoint + "/export", { scope, ...ref, client: "OpenCode" })).mcp
      .worksha_memory;
  const handoff = { name: "memory_handoff", arguments: {} };
  for (const [client, headerKey] of [
    ["Codex", "http_headers"],
    ["Hermes", "headers"],
  ]) {
    const exported = await api(endpoint + "/export", { scope, ...ref, client });
    const server = exported.mcp_servers.worksha_memory;
    assert.deepEqual(Object.keys(server).sort(), [headerKey, "url"]);
    assert.equal(server.url, url + "/task-memory/mcp");
    assert.match(server[headerKey].Authorization, /^Bearer [0-9a-f]{64}$/);
  }
  const agy = (
    await api(endpoint + "/export", { scope, ...ref, client: "Antigravity" })
  ).mcpServers.worksha_memory;
  assert.deepEqual(Object.keys(agy).sort(), ["headers", "serverUrl"]);
  const agyConfig = { url: agy.serverUrl, headers: agy.headers };
  // A rejected export must not revoke the currently approved connection.
  await api(endpoint + "/export", { scope, ...ref, client: "unknown" }, 400);
  assert.equal(
    (await call(agyConfig, "tools/call", handoff)).result.content[0].text,
    result.data.handoff,
  );
  let config = await share();
  await call(agyConfig, "tools/call", handoff, 401);
  assert.equal(
    (await call(config, "initialize", { protocolVersion: "2025-06-18" })).result
      .protocolVersion,
    "2025-06-18",
  );
  assert.equal((await call(config, "tools/list", {})).result.tools.length, 2);
  await call(config, "tools/call", handoff, 401, {
    origin: "http://localhost",
  });
  assert.equal(
    (await call(config, "tools/call", handoff)).result.content[0].text,
    result.data.handoff,
  );
  assert.equal(
    (
      await call(config, "tools/call", {
        ...handoff,
        arguments: { id: randomUUID() },
      })
    ).error.code,
    -32602,
  );
  assert.match(
    (
      await call(config, "tools/call", {
        name: "memory_search",
        arguments: { query: "账单" },
      })
    ).result.content[0].text,
    /账单/,
  );
  assert.equal((await memory(read, scope)).data.share.reads, 2);
  await memory({ action: "revoke", ...ref }, scope);
  await call(config, "tools/call", handoff, 401);
  config = await share();
  const projectId = result.data.task.projectId;
  await api("/api/project-visibility", { projectId, hidden: true }, 200, "PUT");
  const hidden = await memory(list);
  assert.equal(hidden.data.items[0].unavailable, true);
  assert(!JSON.stringify(hidden).includes("导出任务"));
  await api(
    "/api/project-visibility",
    { projectId, hidden: false },
    200,
    "PUT",
  );
  await call(config, "tools/call", handoff, 403);
  scope = (await memory(list)).scope;
  config = await share();
  await enable(false);
  await enable(true);
  await call(config, "tools/call", handoff, 403);
  scope = (await memory(list)).scope;
  config = await share();
  const newRef = await memory(
    { ...save, ...ref, title: "修订后的任务" },
    scope,
  );
  await call(config, "tools/call", handoff, 401);
  await memory({ ...save, ...ref }, scope, 409);
  await stop();
  await start();
  scope = (await sources()).scope;
  assert.equal(
    (await memory({ action: "read", ...newRef }, scope)).data.task.title,
    "修订后的任务",
  );
  const exportClaude = async () =>
    (
      await api(endpoint + "/export", {
        scope,
        ...newRef,
        client: "Claude Code",
      })
    ).mcpServers.worksha_memory;
  const beforeLogin = await exportClaude();
  const credentials = { username: "owner", password: randomUUID() };
  const setup = await api("/api/iam", { kind: "prepare", recovery: false });
  await api("/api/iam", {
    kind: "initialize",
    operationId: setup.operationId,
    displayName: "Fixture Owner",
    ...credentials,
  });
  await call(beforeLogin, "tools/call", handoff, 401);
  await memory(list, undefined, 401);
  const login = async () =>
    (await api("/api/iam", { kind: "login", ...credentials })).session;
  session = await login();
  scope = (await memory(list)).scope;
  const ownerGrant = await exportClaude();
  assert.match(
    (await call(ownerGrant, "tools/call", handoff)).result.content[0].text,
    /JSON/,
  );
  await api("/api/iam", { kind: "logout" });
  session = undefined;
  await call(ownerGrant, "tools/call", handoff, 401);
  session = await login();
  await call(ownerGrant, "tools/call", handoff, 401);
  const client = await exportClaude();
  await api(
    "/api/session-sources",
    { agentId: "claude", enabled: false },
    200,
    "PUT",
  );
  await call(client, "tools/call", handoff, 403);
  await memory({ action: "read", ...newRef }, scope, 409);
  const locked = await memory(list);
  assert.equal(locked.data.items[0].unavailable, true);
  assert(!JSON.stringify(locked).includes("修订后的任务"));
  await memory({ action: "forget", ...newRef }, locked.scope);
  assert.equal((await memory(list)).data.items.length, 0);
  assert.deepEqual(readFileSync(path.join(claude, "test-0.jsonl")), original);
  console.log(
    "PASS task memory • four native sources, isolated projects, revision, restart, MCP, IAM and revocation",
  );
} finally {
  await stop();
  rmSync(root, { recursive: true, force: true });
}
