import assert from "node:assert/strict";
import { spawn, execFileSync } from "node:child_process";
import { randomUUID } from "node:crypto";
import { once } from "node:events";
import fs from "node:fs";
import http from "node:http";
import net from "node:net";
import { tmpdir } from "node:os";
import path from "node:path";
import { createInterface } from "node:readline";
import { DatabaseSync } from "node:sqlite";

const binary = path.resolve(
  process.env.PLUGIN_TEST_BINARY ?? "target/debug/local-agent-service",
);
const root = fs.realpathSync(
  fs.mkdtempSync(path.join(tmpdir(), "plugin-platform-")),
);
const data = path.join(root, "data");
const home = path.join(root, "home");
const source = path.join(home, ".claude", "projects", "fixture");
const key = path.join(root, "publisher.key");
const store = path.join(data, "plugins", "platform.sqlite3");
const main = path.join(data, "local-agent.sqlite3");
const sdk = (...args) =>
  execFileSync(binary, ["--plugin-sdk", ...args], { encoding: "utf8" });
let token;
const timestamp = new Date(Date.now() - 1000).toISOString();
let base;
let child;
let upstream;
let exit;
let stderr = "";

function sql(file, run) {
  // Background refresh may still hold the fixture's SQLite write lock briefly.
  const db = new DatabaseSync(file, { timeout: 2000 });
  try {
    return run(db);
  } finally {
    db.close();
  }
}
const version = (file) =>
  sql(file, (db) => db.prepare("PRAGMA user_version").get().user_version);
async function api(route, body, expected = 200, session, method) {
  const response = await fetch(base + route, {
    method: method ?? (body === undefined ? "GET" : "POST"),
    headers: {
      Authorization: "Bearer " + token,
      "Content-Type": "application/json",
      ...(session ? { "x-local-agent-session": session } : {}),
    },
    body: body === undefined ? undefined : JSON.stringify(body),
    signal: AbortSignal.timeout(20000),
  });
  const value = await response.json();
  assert(
    (Array.isArray(expected) ? expected : [expected]).includes(response.status),
    `${response.status} ${JSON.stringify(value)}`,
  );
  return value;
}
const platform = (route, body, status) =>
  api("/api/plugins/platform/" + route, body, status);
const catalog = async (plugin) =>
  (await platform("contributions")).items.find(
    ({ digest }) => digest === plugin.digest,
  );
const change = (plugin, action) =>
  api("/api/plugins/state", { ...plugin, action });
const manage = (plugin, operation, status) =>
  platform(
    "manage",
    {
      pluginId: plugin.pluginId,
      digest: plugin.digest,
      expectedGrantRevision: plugin.grantRevision,
      operation,
    },
    status,
  );
const query = (plugin, slotOrViewId = "board", context, status) =>
  platform("slot", { ...plugin, slotOrViewId, context }, status);
async function install(folder, rewrite, wasm) {
  const source = path.join(root, randomUUID());
  fs.cpSync(path.join("sdk/plugins/examples", folder), source, {
    recursive: true,
  });
  if (rewrite) {
    const file = path.join(source, "plugin.yaml");
    fs.writeFileSync(file, rewrite(fs.readFileSync(file, "utf8")));
  }
  if (wasm) fs.copyFileSync(wasm, path.join(source, "plugin.wasm"));
  const output = source + ".laplug";
  const packed = JSON.parse(sdk("pack", source, output, key));
  assert.equal(JSON.parse(sdk("check", output)).digest, packed.digest);
  const review = await api("/api/plugins/inspect", { path: output });
  const installed = await api("/api/plugins/install", {
    packageRef: review.packageRef,
    digest: review.digest,
    approvePublisher: true,
  });
  const plugin = { pluginId: installed.manifest.id, digest: installed.digest };
  await change(plugin, "enable");
  return plugin;
}
async function record(
  plugin,
  actionId,
  values = {},
  recordId,
  status = 200,
  expectedValues,
) {
  const current = await catalog(plugin);
  return platform(
    "action",
    {
      ...plugin,
      expectedEpoch: current.epoch,
      expectedGrantRevision: current.grantRevision,
      actionId,
      collection: "cards",
      values,
      recordId,
      expectedValues,
    },
    status,
  );
}
async function directory(plugin, purpose, path, status = 200, saveSnapshots = false, appendImages = false) {
  const current = await catalog(plugin);
  return platform(
    "directory",
    {
      request: { ...plugin, purpose, saveSnapshots, appendImages },
      path,
      expectedGrantRevision: current.grantRevision,
    },
    status,
  );
}
async function attempt(fn) {
  for (let n = 0; n < 36; n++) {
    const result = await fn();
    if (result) return result;
    await new Promise((resolve) => setTimeout(resolve, 250));
  }
  throw Error("等待夹具发布超时");
}

try {
  fs.mkdirSync(source, { recursive: true });
  const album = path.join(root, "相册");
  fs.mkdirSync(album);
  // Keep the fixture's project root stable when TMPDIR is under a Git checkout.
  fs.mkdirSync(path.join(album, ".git"));
  const imagePath = path.join(album, "result.png");
  const reportPath = path.join(album,"排序 预览.html");
  const commitUrl = "https://github.com/team/album/commit/6a1b2c3";
  fs.writeFileSync(reportPath,"<p>private-file-content</p>");
  const photo = Buffer.from(
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=",
    "base64",
  );
  fs.writeFileSync(imagePath, photo);
  fs.utimesSync(imagePath, new Date(timestamp), new Date(timestamp));
  const otherImage = path.join(album, "logo.png");
  fs.copyFileSync(imagePath, otherImage);
  fs.utimesSync(otherImage, new Date(timestamp), new Date(timestamp));
  const nativeRows = [
    {
      type: "user",
      sessionId: "platform-native",
      uuid: "u",
      timestamp,
      cwd: album,
      message: { content: "本机夹具会话" },
    },
    {
      type: "assistant",
      sessionId: "platform-native",
      uuid: "a",
      timestamp,
      message: {
        id: "platform-reply",
        model: "fixture",
        content: [{ type: "text", text: "离线测试\n\n![图标](" + otherImage + ")\n[排序后的截图](" + imagePath + ")\n[预览](排序%20预览.html) [重复](排序%20预览.html) [表格](导出.xlsx) [代码](src/album.ts)\n[提交](" + commitUrl + ")\n[仓库](https://github.com/team/album)" }],
        usage: { input_tokens: 10, output_tokens: 3 },
      },
    },
  ];
  fs.writeFileSync(
    path.join(source, "platform-native.jsonl"),
    nativeRows.map((row) => JSON.stringify(row)).join("\n") + "\n",
  );
  sdk("keygen", key);
  const formats = {
    "plugin.jsonc": `// Normalize authoring formats before signing.
    {"manifest":{"manifestVersion":1,"id":"org.example.rule-formats","publisher":"org.example",
    "version":"1.0.0","displayName":"规则格式测试","hostApi":"^1.0.0","runtime":{"kind":"declarative"},
    "capabilities":["ui.platform@1",]},"platform":{"schemaVersion":1,},}`,
    "plugin.toml": `[manifest]
manifestVersion = 1
id = "org.example.rule-formats"
publisher = "org.example"
version = "1.0.0"
displayName = "规则格式测试"
hostApi = "^1.0.0"
capabilities = ["ui.platform@1"]
[manifest.runtime]
kind = "declarative"
[platform]
schemaVersion = 1
`,
  };
  const normalized = [];
  for (const [name, rules] of Object.entries(formats)) {
    const files = fs.mkdtempSync(path.join(root, "rule-format-"));
    fs.writeFileSync(path.join(files, name), rules);
    const archive = files + ".laplug";
    normalized.push(JSON.parse(sdk("pack", files, archive, key)).digest);
  }
  assert.equal(normalized[0], normalized[1]);
  const env = {
    ...process.env,
    LOCAL_AGENT_SOURCE_HOME: home,
    LOCAL_AGENT_TEST_MEMORY_VAULT: "1",
    LOCAL_AGENT_TEST_IDLE_AGENTS: "1",
  };
  const reservation = net.createServer().listen(0, "127.0.0.1");
  await once(reservation, "listening");
  const gatewayPort = reservation.address().port;
  await new Promise((resolve) => reservation.close(resolve));
  execFileSync(
    binary,
    [
      "gateway",
      "configure",
      "--data-dir",
      data,
      "--listen",
      `127.0.0.1:${gatewayPort}`,
      "--concurrency",
      "2",
    ],
    { env, stdio: "pipe" },
  );
  child = spawn(binary, ["gateway", "serve", "--data-dir", data], {
    env,
    stdio: ["ignore", "pipe", "pipe"],
  });
  exit = once(child, "exit");
  child.stderr.on("data", (chunk) => {
    stderr += chunk;
  });
  const lines = createInterface({ input: child.stdout });
  const [line] = await Promise.race([
    once(lines, "line", { signal: AbortSignal.timeout(20000) }),
    exit.then(() => {
      throw Error(stderr);
    }),
  ]);
  lines.close();
  base = "http://127.0.0.1:" + JSON.parse(line).port;
  token = JSON.parse(
    fs.readFileSync(path.join(data, "runtime/service.json"), "utf8"),
  ).token;
  assert.equal(version(main), 18);

  const externalCatalog = () => api("/api/plugins/catalog");
  const assertIsolated = (directory, error) => {
    assert.equal(directory.readOnly, true);
    assert.equal(directory.platform.ok, false);
    assert.equal(directory.platform.error, error);
    for (const host of ["general", "source", "policy"])
      assert.equal(directory[host].ok, true);
  };
  assert(!fs.existsSync(store));
  assert.equal((await externalCatalog()).platform.ok, true);
  assert(!fs.existsSync(store));
  fs.writeFileSync(store, "", { flag: "wx", mode: 0o600 });
  assertIsolated(await externalCatalog(), "unavailable");
  assert.equal(fs.statSync(store).size, 0);
  fs.unlinkSync(store);

  const board = await install("session-kanban/package");
  const other = await install("session-kanban/package", (text) =>
    text.replace("org.example.session-kanban", "org.example.another-board"),
  );
  await api(
    "/api/session-sources",
    { agentId: "claude", enabled: true },
    200,
    undefined,
    "PUT",
  );
  const session = await attempt(async () =>
    (await api("/api/sessions")).items.find(
      (row) => row.nativeId === "platform-native",
    ),
  );
  const { recordId } = await record(board, "records.create", {
    title: "跑通测试",
    session: session.id,
    state: "待处理",
  });
  const selector = { target: "session", objectId: session.id };
  const cards = () => query(board, "session-card-list", selector);
  assert.equal(
    (await cards()).records[0]._hydrated.session.authorization,
    "unauthorized",
  );
  await manage(await catalog(board), {
    kind: "grant-entity",
    target: "session",
  });
  const authorized = (await cards()).records[0]._hydrated.session;
  assert.equal(authorized.authorization, "authorized");
  assert.equal(authorized.title, "本机夹具会话");
  assert.equal(authorized.totalTokens, 13);
  await manage(await catalog(board), { kind: "revoke-entity", target: "session" });
  const unlinked = (await cards()).records[0];
  assert.equal(unlinked.values.title, "跑通测试");
  assert.equal(unlinked._hydrated.session.authorization, "unauthorized");
  assert.ok(!unlinked._hydrated.session.title);
  await manage(await catalog(board), { kind: "grant-entity", target: "session" });
  assert.equal((await cards()).records[0]._hydrated.session.totalTokens, 13);
  const nativeAccess = (enabled) =>
    api("/api/session-sources", { agentId: "claude", enabled }, 200, undefined, "PUT");
  await nativeAccess(false);
  const withdrawn = (await cards()).records[0];
  assert.equal(withdrawn.values.title, "跑通测试");
  assert.equal(withdrawn._hydrated.session.authorization, "unknown");
  assert.ok(!withdrawn._hydrated.session.title);
  assert.equal(withdrawn._hydrated.session.totalTokens, null);
  await nativeAccess(true);
  await attempt(async () => (await cards()).records[0]._hydrated.session.title === "本机夹具会话");
  console.log("通过：原生会话与看板分别撤权、保留用户字段及重新授权");
  await record(board, "records.move", { state: "进行中" }, recordId);
  await record(
    board,
    "records.update",
    { title: "改名后的卡片" },
    recordId,
    200,
    {
      title: "跑通测试",
    },
  );
  assert.equal(
    (
      await record(
        board,
        "records.update",
        { title: "旧表单" },
        recordId,
        409,
        {
          title: "跑通测试",
        },
      )
    ).code,
    "record_conflict",
  );
  const patched = (await query(board)).records[0].values;
  assert.equal(patched.state, "进行中");
  assert.equal(patched.title, "改名后的卡片");
  assert.equal((await query(other)).records.length, 0);
  await change(board, "disable");
  await query(board, "board", undefined, 400);
  await change(board, "enable");
  assert.equal((await query(board)).records[0].recordId, recordId);
  assert.equal(version(store), 10);
  assert.equal(fs.statSync(store).mode & 0o777, 0o600);
  sql(store, (db) => {
    assert.equal(db.prepare("PRAGMA journal_mode").get().journal_mode, "wal");
    const plan = db
      .prepare(
        "EXPLAIN QUERY PLAN SELECT collection, record_id FROM ext_data_refs WHERE plugin_id=? AND target_kind=? AND target_id=?",
      )
      .all(board.pluginId, "session", session.id);
    assert(
      plan.some(({ detail }) => detail.includes("idx_ext_refs_lookup")),
      JSON.stringify(plan),
    );
    const insert = db.prepare("INSERT INTO ext_data_kv VALUES (?,?,?,?,?)");
    db.exec("BEGIN");
    for (let index = 0; index < 9999; index++)
      insert.run(board.pluginId, "fixture-" + index, "null", 4, timestamp);
    db.exec("COMMIT");
  });
  assert.equal(
    (
      await record(
        board,
        "records.create",
        { title: "超出行数", state: "待处理" },
        undefined,
        400,
      )
    ).code,
    "resource_limit",
  );
  assert.equal((await catalog(board)).usedRows, 10000);
  sql(store, (db) => {
    db.prepare("DELETE FROM ext_data_kv WHERE plugin_id=?").run(board.pluginId);
    db.prepare("INSERT INTO ext_data_kv VALUES (?,?,?,?,?)").run(
      board.pluginId,
      "capacity",
      "null",
      8 * 1048576,
      timestamp,
    );
  });
  assert.equal(
    (
      await record(
        board,
        "records.create",
        { title: "超出容量", state: "待处理" },
        undefined,
        400,
      )
    ).code,
    "resource_limit",
  );
  sql(store, (db) =>
    db.prepare("DELETE FROM ext_data_kv WHERE plugin_id=?").run(board.pluginId),
  );
  await record(board, "records.delete", {}, recordId);
  assert.equal((await cards()).records.length, 0);
  assert.equal(
    sql(
      store,
      (db) => db.prepare("SELECT COUNT(*) AS n FROM ext_data_refs").get().n,
    ),
    0,
  );

  const guest = await install(
    "session-kanban/package",
    (text) =>
      text
        .replace("org.example.session-kanban", "org.example.wasm-kanban")
        .replace(
          "{ kind: declarative }",
          "{ kind: wasm-component, entry: plugin.wasm, abi: local-agent:plugin@1.0.0 }",
        )
        .replace(
          "  schemaVersion: 1\n",
          "  schemaVersion: 1\n  wasm: { render: true, action: true }\n",
        ),
    ".work/plugin-platform-guest.wasm",
  );
  await manage(await catalog(guest), {
    kind: "grant-entity",
    target: "session",
  });
  if (process.platform === "darwin") {
    const workerPids = () => {
      try {
        return execFileSync("/usr/bin/pgrep", ["-P", String(child.pid)], {
          encoding: "utf8",
          stdio: ["ignore", "pipe", "ignore"],
        }).trim().split(/\s+/).filter(Boolean).map(Number);
      } catch {
        return [];
      }
    };
    const before = new Set(workerPids());
    const old = await catalog(guest);
    const rendering = query(guest, "board", undefined, 403).then(
      (value) => ({ value }),
      (error) => ({ error }),
    );
    let worker;
    const startup = performance.now() + 2000;
    try {
      while (worker === undefined && performance.now() < startup) {
        worker = workerPids().find((pid) => !before.has(pid));
        if (worker === undefined) await new Promise((resolve) => setTimeout(resolve, 8));
      }
      assert(worker, "the render fixture did not start a Worker");
      process.kill(worker, "SIGSTOP");
      await manage(old, { kind: "revoke-entity", target: "session" });
      let timer;
      const result = await Promise.race([
        rendering,
        new Promise((_, reject) => {
          timer = setTimeout(() => reject(Error("render did not cancel on platform revision change")), 1500);
        }),
      ]).finally(() => clearTimeout(timer));
      if (result.error) throw result.error;
      assert.equal(result.value.code, "grant_revoked");
    } finally {
      if (worker !== undefined && workerPids().includes(worker)) {
        try { process.kill(worker, "SIGCONT"); } catch {}
      }
      await rendering;
    }
    await manage(await catalog(guest), { kind: "grant-entity", target: "session" });
  }
  const boardView = await query(guest);
  const operation = {
    ...guest,
    storeId: boardView.actionStoreId,
    operationId: randomUUID(),
    expectedEpoch: boardView.epoch,
    expectedGrantRevision: boardView.grantRevision,
    actionId: "records.create",
    collection: "cards",
    values: { title: "验证", session: session.id, state: "待处理" },
  };
  assert.deepEqual(
    await platform("action", { ...operation, receiptOnly: true }),
    { pending: true },
  );
  const receipts = await Promise.all([
    platform("action", operation),
    platform("action", operation),
  ]);
  assert.deepEqual(receipts[0], receipts[1]);
  assert.deepEqual(
    await platform("action", { ...operation, receiptOnly: true }),
    receipts[0],
  );
  assert.equal(
    (
      await platform(
        "action",
        { ...operation, values: { ...operation.values, title: "不同请求" } },
        409,
      )
    ).code,
    "operation_conflict",
  );
  await record(
    guest,
    "records.create",
    { title: "拒绝", state: "待处理" },
    undefined,
    403,
  );
  assert.equal((await query(guest)).records[0].values.title, "已核对 · 验证");
  assert.equal(
    sql(
      store,
      (db) =>
        db
          .prepare(
            "SELECT value_json FROM ext_data_kv WHERE plugin_id=? AND key='test-count'",
          )
          .get(guest.pluginId).value_json,
    ),
    "1",
  );

  const obs = path.join(data, "observation", "observations.sqlite3");
  const secret = "sk-platform-upstream-secret";
  const lan = "platform-client-secret-fingerprint";
  const observe = (id) =>
    sql(obs, (db) => {
      const row = {
        id,
        startedAt: timestamp,
        endedAt: timestamp,
        status: "success",
        agentId: "claude",
        model: secret,
        provider: "Synthetic gateway",
        endpoint: "https://example.invalid/" + secret,
        client: { id: lan, name: "Synthetic client", peer: "192.0.2.1" },
        bindingRevision: 1,
        durationMs: 1,
        protocol: "messages",
        revision: 1,
        usage: { inputTokens: 2, outputTokens: 3 },
      };
      db.prepare("INSERT INTO model_observations VALUES (?,?,?,?)").run(
        row.id,
        timestamp,
        1,
        JSON.stringify(row),
      );
    });
  observe("platform-request");
  let quotaArchive;
  for (const [example, suffix, exported, cursor] of [
    ["gateway-log-archive/package", ".jsonl", 1, "platform-request"],
    [
      "gateway-log-archive/otel-package",
      ".log",
      2,
      "platform-request-next.jsonl",
    ],
  ]) {
    const sink = await install(example);
    const target = fs.mkdtempSync(path.join(root, "archive-"));
    await directory(sink, "log-sink", target);
    const flush = (expected = 200) =>
      attempt(async () => {
        const result = await manage(
          await catalog(sink),
          { kind: "flush-sink" },
          [expected, 503],
        );
        return result.code === "busy" ? null : result;
      });
    const summary = await flush();
    assert.equal(summary.exportedRows, exported);
    const output = fs
      .readdirSync(target)
      .filter((name) => name.endsWith(suffix));
    assert.equal(output.length, 1);
    const body = fs.readFileSync(path.join(target, output[0]), "utf8");
    assert(!body.includes(secret) && !body.includes(lan));
    assert.equal((await flush()).exportedRows, exported);
    assert.equal(summary.quotaBytes, 512 * 1048576);
    sql(store, (db) =>
      db
        .prepare(
          "UPDATE ext_sink_grants SET quota_bytes=written_bytes WHERE plugin_id=?",
        )
        .run(sink.pluginId),
    );
    observe("platform-request-next" + suffix);
    assert.equal((await flush(400)).code, "resource_limit");
    const limited = (await catalog(sink)).sink;
    assert.equal(limited.lastError, "resource_limit");
    assert.equal(limited.exportedRows, exported);
    assert.deepEqual(fs.readdirSync(target), output);
    assert.equal(
      sql(
        store,
        (db) =>
          db
            .prepare(
              "SELECT last_request_id FROM ext_sink_cursors WHERE plugin_id=?",
            )
            .get(sink.pluginId).last_request_id,
      ),
      cursor,
    );
    fs.renameSync(target, target + "-previous");
    fs.mkdirSync(target);
    assert.equal((await flush(403)).code, "grant_revoked");
    await manage(await catalog(sink), {
      kind: "revoke-directory",
      purpose: "log-sink",
    });
    assert.equal((await flush(403)).code, "permission_denied");
    await api("/api/snapshot");
    if (suffix === ".jsonl") {
      quotaArchive = {
        sink,
        flush,
        target: target + "-previous",
        file: output[0],
        body,
      };
    }
  }

  const agent = await install("cursor-dir-agent/package");
  const unsafeSource = fs.mkdtempSync(path.join(root, "unsafe-mapper-"));
  fs.writeFileSync(
    path.join(unsafeSource, "plugin.yaml"),
    fs
      .readFileSync(
        "sdk/plugins/examples/cursor-dir-agent/package/plugin.yaml",
        "utf8",
      )
      .replace("**/agent-transcripts", "../agent-transcripts"),
  );
  assert.throws(() =>
    execFileSync(
      binary,
      ["--plugin-sdk", "pack", unsafeSource, unsafeSource + ".laplug", key],
      { stdio: "pipe" },
    ),
  );
  const directoryRoot = fs.mkdtempSync(path.join(root, "cursor-"));
  const transcripts = path.join(directoryRoot, "project", "agent-transcripts");
  fs.mkdirSync(transcripts, { recursive: true });
  const outside = fs.mkdtempSync(path.join(root, "outside-"));
  const hidden = path.join(outside, "private.jsonl");
  fs.writeFileSync(
    hidden,
    JSON.stringify({
      session_id: "outside",
      first_user_prompt: "private sentinel",
    }) + "\n",
  );
  fs.symlinkSync(hidden, path.join(transcripts, "symlink.jsonl"));
  fs.linkSync(hidden, path.join(transcripts, "hardlink.jsonl"));
  const currentAt = new Date().toISOString();
  const oldAt = new Date(Date.now() - 120_000).toISOString();
  for (const id of ["first", "second"]) {
    const at = id === "first" ? currentAt : oldAt;
    fs.writeFileSync(
      path.join(transcripts, id + ".jsonl"),
      JSON.stringify({
        session_id: id,
        first_user_prompt: id,
        workspace_root: path.join(directoryRoot, "project"),
        model_slug: "fixture-cursor-model",
        created_at: at,
        updated_at: at,
        usage: { input: 21, output: 3 },
        activity: { phase: id === "first" ? "generating" : "running", at },
        messages: Array.from(
          { length: id === "first" ? 35 : 1 },
          (_, index) => ({
            role: index % 2 === 0 ? "user" : "assistant",
            text: `directory-body-${id}-${index}`,
          }),
        ),
      }) + "\n",
    );
  }
  const alias = path.join(root, "alias");
  fs.symlinkSync(directoryRoot, alias);
  await directory(agent, "source-read", alias, 403);
  await directory(agent, "source-read", directoryRoot);
  const capabilities = [
    "domain.activity-source",
    "domain.project-source",
    "domain.session-source",
  ];
  const catalogEntries = (await api("/api/domain/capabilities")).entries.filter(
    ({ provider }) => provider.pluginId === agent.pluginId,
  );
  assert.deepEqual(
    catalogEntries.map(({ provider }) => provider.capability.name).sort(),
    capabilities,
  );
  const published = (await api("/api/snapshot")).agents.find(
    (item) => item.pluginId === agent.pluginId,
  );
  assert.deepEqual(
    [...published.capabilities].sort(),
    capabilities.map((name) => name + "@1"),
  );
  const malformed = path.join(transcripts, "broken.jsonl");
  fs.writeFileSync(malformed, "{");
  assert.equal(
    (await api("/api/domain/source-refresh", agent, 400)).code,
    "invalid_record",
  );
  const stale = (await api("/api/domain/capabilities")).entries.filter(
    ({ provider }) => provider.pluginId === agent.pluginId,
  );
  assert(
    stale.length && stale.every((entry) => entry.status.freshness === "stale"),
  );
  fs.unlinkSync(malformed);
  await api("/api/domain/source-refresh", agent);
  const domain = await api("/api/domain/directory");
  assert(JSON.stringify(domain).includes(agent.pluginId));
  const scope = { kind: "external", sourceIds: [agent.pluginId + ":source"] };
  const sessionQuery = {
    scope,
    filter: { query: null, productId: null, days: null },
    snapshotToken: null,
    cursor: null,
  };
  const mapped = await api("/api/domain/sessions", sessionQuery);
  assert.deepEqual(mapped.items.map(({ record }) => record.nativeId).sort(), [
    "first",
    "second",
  ]);
  const { record: first } = mapped.items.find(
    ({ record }) => record.nativeId === "first",
  );
  const { record: second } = mapped.items.find(
    ({ record }) => record.nativeId === "second",
  );
  assert.equal(first.usage.totalTokens, "24");
  assert.equal(Date.parse(first.updatedAt), Date.parse(currentAt));
  assert(!JSON.stringify(mapped).includes("directory-body"));
  const factQuery = {
    scope,
    kind: "project",
    sessionId: null,
    projectId: null,
    responseId: null,
    snapshotToken: null,
    cursor: null,
  };
  const projects = await api("/api/domain/facts", factQuery);
  assert.equal(projects.items.length, 1);
  assert.equal(projects.items[0].value.value.name, "project");
  assert.equal(projects.items[0].id, first.projectRef);
  assert.equal(first.projectRef, second.projectRef);
  const members = await api("/api/domain/facts", {
    ...factQuery,
    kind: "session",
    projectId: first.projectRef,
  });
  assert.deepEqual(
    members.items.map(({ id }) => id).sort(),
    [first.id, second.id].sort(),
  );
  const activityQuery = {
    scope,
    rangeSeconds: 600,
    productId: null,
    sessionId: null,
    includeGateway: false,
    includeHistorical: false,
  };
  const activity = await api("/api/domain/activity", activityQuery);
  const reported = activity.items.find(
    ({ sessionId }) => sessionId === first.id,
  );
  assert.equal(reported.state, "current");
  assert.equal(reported.phase, "generating");
  assert.equal(reported.model, "fixture-cursor-model");
  assert.equal(reported.measurements, null);
  assert.equal(
    activity.items.find(({ sessionId }) => sessionId === second.id).state,
    "expired",
  );
  const bodyQuery = {
    sessionId: first.id,
    snapshotToken: mapped.snapshotToken,
    cursor: null,
    anchor: null,
  };
  const bodyRoute = "/api/domain/conversation";
  const firstPage = (await api(bodyRoute, bodyQuery)).conversation;
  assert.equal(firstPage.events.length, 32);
  assert.equal(firstPage.events[0].text, "directory-body-first-0");
  assert.equal(firstPage.complete, false);
  assert.equal(firstPage.events[1].role, "assistant");
  assert.equal(
    (
      await api(
        bodyRoute,
        {
          ...bodyQuery,
          sessionId: second.id,
          cursor: firstPage.nextCursor,
        },
        409,
      )
    ).code,
    "stale_snapshot",
  );
  const lastPage = (
    await api(bodyRoute, { ...bodyQuery, cursor: firstPage.nextCursor })
  ).conversation;
  assert.equal(lastPage.complete, true);
  assert.deepEqual(
    lastPage.events.map(({ text }) => text),
    [32, 33, 34].map((index) => `directory-body-first-${index}`),
  );
  const anchored = (
    await api("/api/domain/fact-conversation", {
      ...bodyQuery,
      snapshotToken: members.snapshotToken,
      anchor: firstPage.events[2].id,
    })
  ).conversation;
  assert.equal(anchored.events[0].id, firstPage.events[2].id);
  const visibility = {
    sourceId: scope.sourceIds[0],
    projectId: first.projectRef,
  };
  await api("/api/domain/project-visibility", { ...visibility, hidden: true });
  const hiddenDirectory = await api("/api/sessions?includeGateway=true&agent=" + encodeURIComponent(agent.pluginId + ":source"));
  const retained = hiddenDirectory.items.find((session) => session.id === first.id);
  assert.ok(retained, "隐藏目录项目后仍应保留会话");
  for (const field of ["projectId", "projectName", "projectRoot", "projectPath"]) {
    assert.ok(!retained[field]);
  }
  const hiddenProjects = await api("/api/domain/facts", factQuery);
  assert.equal(hiddenProjects.items.length, 0);
  assert.equal(hiddenProjects.hiddenProjects[0].id, first.projectRef);
  const visibleSessions = await api("/api/domain/sessions", sessionQuery);
  assert.equal(visibleSessions.items.length, 2);
  for (const { record } of visibleSessions.items) {
    assert.ok(!record.projectRef);
    assert.equal(record.usage.totalTokens, mapped.items.find((item) => item.record.id === record.id).record.usage.totalTokens);
  }
  assert.equal((await api(bodyRoute, bodyQuery, 409)).code, "stale_snapshot");
  const visibleBody = await api(bodyRoute, { ...bodyQuery, snapshotToken: visibleSessions.snapshotToken });
  assert.equal(visibleBody.conversation.events[0].text, "directory-body-first-0");
  await api("/api/domain/project-visibility", { ...visibility, hidden: false });
  assert.equal(
    (await api("/api/domain/facts", factQuery)).items[0].id,
    first.projectRef,
  );
  const importedId = first.id;
  await record(board, "records.create", {
    title: "目录会话关联",
    session: importedId,
    state: "待处理",
  });
  const importedSummary = async () =>
    (
      await query(board, "session-card-list", {
        target: "session",
        objectId: importedId,
      })
    ).records[0]._hydrated.session;
  assert.equal((await importedSummary()).authorization, "unauthorized");
  await manage(await catalog(board), {
    kind: "grant-entity",
    target: "session",
  });
  const imported = await importedSummary();
  assert.equal(imported.authorization, "authorized");
  assert.equal(imported.model, "fixture-cursor-model");
  assert.equal(imported.sourceId, agent.pluginId + ":source");
  assert.equal(imported.totalTokens, 24);
  assert.equal(imported.activityState, "generating");
  await manage(await catalog(board), { kind: "revoke-entity", target: "session" });
  const unlinkedDirectory = await importedSummary();
  assert.equal(unlinkedDirectory.authorization, "unauthorized");
  assert.ok(!unlinkedDirectory.title);
  assert.ok(!unlinkedDirectory.model);
  await manage(await catalog(board), { kind: "grant-entity", target: "session" });
  assert.equal((await importedSummary()).totalTokens, 24);
  const secondFile = path.join(transcripts, "second.jsonl");
  fs.rmSync(secondFile);
  fs.symlinkSync(hidden, secondFile);
  assert.equal(
    (await api(bodyRoute, { ...bodyQuery, sessionId: second.id }, 409)).code,
    "stale_snapshot",
  );
  await manage(await catalog(agent), {
    kind: "revoke-directory",
    purpose: "source-read",
  });
  const revoked = await importedSummary();
  assert.equal(revoked.authorization, "unknown");
  assert.equal(revoked.model, null);
  assert.equal(revoked.sourceId, undefined);
  const retainedCard = await query(board, "session-card-list", {
    target: "session", objectId: importedId,
  });
  assert.equal(retainedCard.records[0].values.title, "目录会话关联");
  await api(
    "/api/domain/project-visibility",
    { ...visibility, hidden: true },
    403,
  );
  assert.equal((await api(bodyRoute, bodyQuery, 409)).code, "stale_snapshot");
  assert.equal((await api("/api/domain/facts", factQuery)).items.length, 0);
  assert.equal(
    (await api("/api/domain/activity", activityQuery)).items.length,
    0,
  );
  await directory(agent, "source-read", directoryRoot);
  assert.equal((await api(bodyRoute, bodyQuery, 409)).code, "stale_snapshot");
  const restoredSessions = await api("/api/domain/sessions", sessionQuery);
  assert.deepEqual(
    restoredSessions.items.map(({ record }) => record.id),
    [first.id],
  );
  assert.equal(
    (
      await api(bodyRoute, {
        ...bodyQuery,
        snapshotToken: restoredSessions.snapshotToken,
      })
    ).conversation.events[0].text,
    "directory-body-first-0",
  );
  // A legacy source exposes only the authorized cached summary. Neither
  // session references nor its original file grant replace unified consent.
  const legacy = await install("aurora-agent/package");
  const history = path.join(root, "legacy.jsonl");
  fs.copyFileSync("sdk/plugins/fixtures/aurora.jsonl", history);
  await api("/api/plugins/source", { ...legacy, path: history });
  await api("/api/plugins/action", { ...legacy, action: { kind: "refresh" } });
  const approveLegacy = await api("/api/domain/consent-review", legacy);
  await api("/api/domain/consent", {
    ...legacy, enabled: true, persistMetadata: false, reviewRef: approveLegacy.reviewRef,
  });
  const legacySource = legacy.pluginId + ":source";
  const legacyPage = await api("/api/domain/sessions", {
    scope: { kind: "external", sourceIds: [legacySource] },
    filter: { query: null, productId: null, days: null },
    snapshotToken: null, cursor: null,
  });
  const legacySession = legacyPage.items[0].record;
  await record(board, "records.create", {
    title: "保留用户卡片", session: legacySession.id, state: "待处理",
  });
  const legacyCard = async () => (await query(board, "session-card-list", {
    target: "session", objectId: legacySession.id,
  })).records[0];
  const linked = (await legacyCard())._hydrated.session;
  assert.equal(linked.authorization, "authorized");
  assert.equal(linked.sourceId, legacySource);
  assert.equal(linked.title, legacySession.title);
  assert.equal(linked.model, null);
  await manage(await catalog(board), { kind: "revoke-entity", target: "session" });
  assert.equal((await legacyCard())._hydrated.session.authorization, "unauthorized");
  await manage(await catalog(board), { kind: "grant-entity", target: "session" });
  assert.equal((await legacyCard())._hydrated.session.title, legacySession.title);
  await api("/api/domain/consent", {
    ...legacy, enabled: false, persistMetadata: false,
    reviewRef: (await api("/api/domain/consent-review", legacy)).reviewRef,
  });
  const retired = await legacyCard();
  assert.equal(retired.values.title, "保留用户卡片");
  assert.equal(retired._hydrated.session.authorization, "unknown");
  assert.ok(!retired._hydrated.session.title);
  console.log("通过：Legacy 摘要、看板授权及来源撤权、Directory 隐藏项目保留会话");
  const adapter = await install("unified-provider/package");
  const catalogPolicy = await api("/api/provider-catalog/status", adapter);
  assert.equal(catalogPolicy.policy.path, "/catalog");
  const gatewayProtocol = await api("/api/plugin-extensions/status", adapter);
  assert.equal(gatewayProtocol.policy.protocol.baseProtocol, "responses");
  const quotaSecret = "platform-local-quota-fixture";
  let catalogCalls = 0;
  const modelCalls = [];
  let journalTest = false;
  let journalPrompt;
  upstream = http.createServer(async (request, response) => {
    if (request.headers.authorization !== "Bearer " + quotaSecret) {
      response.writeHead(401).end();
      return;
    }
    if (request.method === "GET" && request.url === "/v1/catalog") {
      catalogCalls++;
      response.writeHead(200, { "Content-Type": "application/json" }).end(
        JSON.stringify({
          entries: [
            {
              key: "fixture-model",
              label: "目录夹具模型",
              window: 32768,
              outputLimit: 4096,
            },
          ],
          balance: "12.5",
          limit: "50",
          unit: "credits",
          expiresAt: null,
        }),
      );
      return;
    }
    if (journalTest && request.method === "POST" &&
        ["/v1/responses", "/v1/chat/completions"].includes(request.url)) {
      const chunks = [];
      for await (const chunk of request) chunks.push(chunk);
      journalPrompt = Buffer.concat(chunks).toString("utf8");
      // Overwrite the artifact *while* the model is producing its response.
      fs.writeFileSync(imagePath, "new revision");
      const text = "## 相册 · 排序\n\n把没有日期的照片放到了最后。";
      response.writeHead(200, { "Content-Type": "application/json" }).end(
        JSON.stringify({output_text:text,choices:[{message:{content:text}}]}),
      );
      return;
    }
    if (request.method === "POST" && request.url === "/v1/responses") {
      const chunks = [];
      for await (const chunk of request) chunks.push(chunk);
      const body = JSON.parse(Buffer.concat(chunks).toString("utf8"));
      modelCalls.push(body);
      const completed = {
        id: "platform-composite-response",
        object: "response",
        status: "completed",
        model: "fixture-model",
        output: [
          {
            type: "message",
            id: "platform-composite-message",
            role: "assistant",
            content: [
              {
                type: "output_text",
                text: "COMPOSITE_OFFLINE",
                annotations: [],
              },
            ],
          },
        ],
        usage: { input_tokens: 3, output_tokens: 2, total_tokens: 5 },
      };
      response.writeHead(200, { "Content-Type": "text/event-stream" }).end(
        [
          {
            type: "response.output_text.delta",
            output_index: 0,
            delta: "COMPOSITE_OFFLINE",
          },
          { type: "response.completed", response: completed },
        ]
          .map((event) => `data: ${JSON.stringify(event)}\n\n`)
          .join(""),
      );
      return;
    }
    response.writeHead(404).end();
  });
  upstream.listen(0, "127.0.0.1");
  await once(upstream, "listening");
  const credential = await api("/api/provider-credentials", {
    label: "Platform fixture",
    secret: quotaSecret,
  });
  const provider = (await api("/api/snapshot")).providers.find(
    (row) => row.id === "openai",
  );
  await api(
    "/api/providers",
    {
      ...provider,
      ...credential,
      endpoint: `http://127.0.0.1:${upstream.address().port}/v1`,
      model: "fixture-model",
      models: ["fixture-model"],
      configured: true,
    },
    200,
    undefined,
    "PUT",
  );
  const saved = (await api("/api/snapshot")).providers.find(
    ({ id }) => id === "openai",
  );
  const target = {
    kind: "saved",
    providerId: saved.id,
    expectedRevision: String(saved.revision),
  };
  const catalogAction = (action, status) =>
    api("/api/provider-catalog/action", { ...adapter, action }, status);
  assert.equal(catalogCalls, 0);
  let binding = (
    await catalogAction({ kind: "bind", target, allowPrivateNetwork: false })
  ).bindings[0];
  const readCatalog = (status) =>
    catalogAction(
      { kind: "read", bindingId: binding.bindingId, target },
      status,
    );
  await readCatalog(403);
  assert.equal(catalogCalls, 0);
  binding = (
    await catalogAction({ kind: "bind", target, allowPrivateNetwork: true })
  ).bindings[0];
  const result = await readCatalog();
  assert.equal(catalogCalls, 1);
  assert.deepEqual(
    result.models.map(({ id, name, contextWindow, maxOutputTokens }) => ({
      id,
      name,
      contextWindow,
      maxOutputTokens,
    })),
    [
      {
        id: "fixture-model",
        name: "目录夹具模型",
        contextWindow: 32768,
        maxOutputTokens: 4096,
      },
    ],
  );
  assert.equal(new URL(result.sourceUrl).pathname, "/v1/catalog");
  assert(!JSON.stringify(result).includes(quotaSecret));
  assert.deepEqual(
    (await api("/api/snapshot")).providers.find(({ id }) => id === saved.id),
    saved,
  );

  await api("/api/plugins/action", {
    ...adapter,
    action: {
      kind: "bind-connection",
      providerId: "openai",
      allowPrivateNetwork: true,
    },
  });
  await api("/api/plugins/action", { ...adapter, action: { kind: "refresh" } });
  const quota = await api("/api/plugins/view", {
    pluginId: adapter.pluginId,
    viewId: "quota",
  });
  assert.equal(quota.quota.remaining, "12.5");
  assert.equal(catalogCalls, 2);
  assert(!JSON.stringify(quota).includes(quotaSecret));
  const protocolAction = (action) =>
    api("/api/plugin-extensions/action", { ...adapter, action });
  const bindProtocol = (allowPrivateNetwork) =>
    protocolAction({
      kind: "bind-protocol",
      providerId: saved.id,
      allowPrivateNetwork,
    });
  await bindProtocol(false);
  const client = await api("/api/gateway-lan/clients", {
    name: "Composite provider fixture",
    agent: "codex",
    providerId: saved.id,
    models: ["fixture-model"],
    concurrency: 2,
  });
  const modelCall = () =>
    fetch(`http://127.0.0.1:${gatewayPort}/v1/responses`, {
      method: "POST",
      headers: {
        Authorization: "Bearer " + client.key,
        "Content-Type": "application/json",
      },
      body: JSON.stringify({
        model: "fixture-model",
        input: "synthetic platform response",
        stream: true,
      }),
      signal: AbortSignal.timeout(20000),
    });
  let reply = await modelCall();
  assert.equal(reply.status, 502);
  await reply.arrayBuffer();
  assert.equal(modelCalls.length, 0);
  await protocolAction({ kind: "unbind-protocol" });
  await bindProtocol(true);
  reply = await modelCall();
  assert.equal(reply.status, 200);
  const stream = await reply.text();
  assert.match(stream, /COMPOSITE_OFFLINE/);
  assert.match(stream, /"type":"response.completed"/);
  assert(!stream.includes(quotaSecret) && !stream.includes(client.key));
  assert.equal(modelCalls.length, 1);
  assert.equal(modelCalls[0].model, "fixture-model");
  assert.equal(modelCalls[0].stream, true);
  assert(
    JSON.stringify(modelCalls[0].input).includes("synthetic platform response"),
  );
  await attempt(async () =>
    (await api("/api/requests")).items.find(
      (row) => row.client?.id === client.id && row.status === "success",
    ),
  );
  await directory(quotaArchive.sink, "log-sink", quotaArchive.target);
  assert.equal((await quotaArchive.flush(400)).code, "resource_limit");
  reply = await modelCall();
  assert.equal(reply.status, 200);
  assert.match(await reply.text(), /COMPOSITE_OFFLINE/);
  assert.equal(modelCalls.length, 2);
  await attempt(async () => {
    const successes = (await api("/api/requests")).items.filter(
      (row) => row.client?.id === client.id && row.status === "success",
    );
    return successes.length === 2;
  });
  assert.equal((await quotaArchive.flush(400)).code, "resource_limit");
  sql(obs, (db) =>
    db
      .prepare("DELETE FROM model_observations WHERE id=?")
      .run("platform-request-next.jsonl"),
  );
  assert.equal((await quotaArchive.flush(409)).code, "source_changed");
  assert.equal(
    fs.readFileSync(path.join(quotaArchive.target, quotaArchive.file), "utf8"),
    quotaArchive.body,
  );
  assert.equal(version(main), 18);

  // Use the signed Wasm example on an existing declarative journal. Rendering
  // the stored document must work without a provider or another model request.
  const legacyNotes = await install("activity-journal");
  const output = path.join(root, "journal-output");
  fs.mkdirSync(output);
  await directory(legacyNotes, "journal-output", output);
  const noteId = randomUUID().replaceAll("-", "");
  const markdown = "## 相册 · 排序\n\n**没有日期的放在最后**。\n\n![外部图片](https://invalid.example/photo)";
  sql(store, (db) =>
    db.prepare(
      `INSERT INTO ext_journal_notes
       (plugin_id,note_id,cadence,window_start,window_end,date_key,time_label,
        title,generator_label,request_count,relative_path,markdown,created_at,session_count)
       VALUES (?,?,'1h','2026-12-12T00:00:00Z','2026-12-12T01:00:00Z','2026-12-12','09:00',
               '示例笔记','本地夹具',0,'private-source.md',?,?,1)`,
    ).run(legacyNotes.pluginId, noteId, markdown, timestamp),
  );
  let renderedNotes = await install("activity-journal-renderer/package");
  const journal = (await query(renderedNotes, "journal-notes")).journal;
  assert.equal(journal.storagePath, output);
  assert.equal(journal.selectedNote.markdown, markdown);
  assert.equal(journal.selectedNote.document, undefined);
  const documentQuery = (filter, expected) =>
    platform("slot", { ...renderedNotes, slotOrViewId: "journal-notes", filter }, expected);
  await documentQuery({ document: "note" }, 400);
  await documentQuery({ noteId, document: "report", markdown: "forged" }, 400);
  await documentQuery({ noteId: "missing", document: "report" }, 404);
  for (const document of ["note", "report"]) {
    const result = await documentQuery({ noteId, document });
    const { html, css } = result.journal.selectedNote.document;
    assert(html.includes("<h2>相册 · 排序</h2>"));
    assert(html.includes("<strong>没有日期的放在最后</strong>"));
    assert(!/private-source|invalid\.example|<img/.test(html));
    assert(css.includes(".jr-prose"));
    assert.equal(html.includes("活动洞察"), document === "report");
    assert.equal(html.includes("data-illustration"), document === "report");
  }
  // Reopen a saved note with real, time-matched evidence. The output folder
  // and send scope alone never authorize reading images.
  const insight = { projects: [{ name: "相册", sessions: 1 }], partial: false,
    unassignedSessions: 0, sessionsWithWrites: 0, sessionsWithIssues: 0,
    successfulRequests: 0, failedRequests: 0, interruptedRequests: 0 };
  sql(store, (db) => db.prepare(
    "UPDATE ext_journal_notes SET window_start=?,window_end=?,insights=? WHERE note_id=?",
  ).run(new Date(Date.parse(timestamp)-10000).toISOString(),
        new Date(Date.parse(timestamp)+10000).toISOString(), JSON.stringify(insight), noteId));
  const illustrated = async (document = "note") =>
    (await documentQuery({ noteId, document })).journal.selectedNote;
  assert.equal((await illustrated()).sessionImages, undefined);
  for (const mode of ["note","report"]) {
    const detail = await illustrated(mode);
    assert.deepEqual(detail.sessionDeliveries.map(d=>d.label).sort(),[commitUrl,"排序 预览.html","导出.xlsx"].sort());
    assert.equal(detail.document.html.match(/data-session-delivery=/g).length,3);
    assert(!detail.document.html.includes(commitUrl) && !detail.document.html.includes("排序 预览.html"));
    assert(!JSON.stringify(detail).includes(album) && !JSON.stringify(detail).includes("private-file-content"));
    const lookup=async (deliveryId,status) => documentQuery({document:"note",noteId,deliveryId},status);
    assert.equal((await lookup(detail.sessionDeliveries.find(d=>d.kind==="html").id)).target,reportPath);
    assert.equal((await lookup(detail.sessionDeliveries.find(d=>d.kind==="commit").id)).target,commitUrl);
    await lookup("0".repeat(64),404);
    await lookup(reportPath,400);
  }
  assert.equal((await query(renderedNotes, "journal-notes")).journal.selectedNote.sessionDeliveries, undefined);
  await directory(renderedNotes, "journal-images", album);
  assert.equal((await query(renderedNotes, "journal-notes")).journal.selectedNote.sessionImages, undefined);
  for (const mode of ["note", "report"]) {
    const selected = await illustrated(mode);
    assert.equal(selected.sessionImages?.length, 1, "授权目录内有这段时间的助手配图");
    const [local] = selected.sessionImages;
    assert.equal(local.project, "相册");
    assert.equal(local.kind, "screenshot");
    assert(selected.document.html.includes("相册 · 产物截图 · "));
    assert(local.jpeg.startsWith("/9j/"));
    assert(selected.document.html.includes('data-session-image="0"'));
    assert(!selected.document.html.includes(local.jpeg));
    assert(!JSON.stringify(selected).includes(imagePath));
  }
  fs.unlinkSync(otherImage);
  fs.renameSync(imagePath, imagePath + ".old");
  fs.symlinkSync(imagePath + ".old", imagePath);
  assert.equal((await illustrated()).sessionImages, undefined);
  fs.unlinkSync(imagePath);
  fs.renameSync(imagePath + ".old", imagePath);
  const replaced = new Date(Date.parse(timestamp) + 5000);
  fs.utimesSync(imagePath, replaced, replaced);
  assert.equal((await illustrated()).sessionImages, undefined, "展示后又被覆盖的图片不能冒充旧结果");
  fs.utimesSync(imagePath, new Date(timestamp), new Date(timestamp));
  fs.linkSync(imagePath, imagePath + ".link");
  assert.equal((await illustrated()).sessionImages, undefined, "不跟随硬链接");
  fs.unlinkSync(imagePath + ".link");
  assert.equal((await illustrated()).sessionImages?.length, 1);
  assert(!((await query(renderedNotes, "journal-notes")).journal.snapshotEnabled));
  const original = (await illustrated()).sessionImages[0];
  const primary = path.join(root, "primary");
  fs.mkdirSync(primary);
  await directory(renderedNotes, "journal-images", primary, 403, true, true);
  await directory(renderedNotes, "journal-images", primary, 200, true);
  const missing = await illustrated();
  assert.equal(missing.sessionImages, undefined);
  assert(missing.document.html.includes("添加图片目录"));
  assert(!missing.document.html.includes(imagePath));
  await directory(renderedNotes, "journal-images", album, 200, true, true);
  await directory(renderedNotes, "journal-images", album, 400, true, true);
  assert.deepEqual((await illustrated()).sessionImages, [original]);
  assert.deepEqual((await illustrated("report")).sessionImages, [original]);
  const setJournal = async (operation) => manage(await catalog(renderedNotes), operation);
  await setJournal({
    kind: "configure-journal", cadence: "manual", targetKind: "provider", targetId: saved.id,
  });
  const settings = (await query(renderedNotes, "journal-notes")).journal;
  assert(settings.snapshotEnabled);
  assert.equal(settings.imageDirectory, primary);
  assert.deepEqual(settings.additionalImageDirectories, [album]);
  await setJournal({kind:"authorize-journal", reviewRef:settings.sendReview, excerpts:true, diagnostics:false});
  journalTest = true;
  const fresh = await setJournal({kind:"run-journal", cadence:"1h"});
  assert(journalPrompt.includes("小时报帮你接着干") && journalPrompt.includes("旁观者"));
  assert(!journalPrompt.includes("月报回看") && !journalPrompt.includes("journal:overview"));
  assert(!journalPrompt.includes(imagePath) && !journalPrompt.includes(original.jpeg));
  assert.equal(fs.readFileSync(imagePath, "utf8"), "new revision");
  const snapshotId = fresh.selectedNote.noteId;
  const retainedStage = async (document) =>
    (await documentQuery({noteId:snapshotId,document})).journal.selectedNote;
  assert.equal((await illustrated()).sessionImages, undefined, "旧笔记不能借用另一篇的快照");
  fs.unlinkSync(imagePath);
  for (const mode of ["note","report"]) {
    const detail = await retainedStage(mode);
    assert.deepEqual(detail.sessionImages,[original]);
    assert(detail.document.html.includes("相册 · 产物截图 · "));
  }
  const stored = () => sql(store, db => db.prepare("SELECT COUNT(*) AS n FROM ext_journal_snapshots").get().n);
  assert.equal(stored(),1);
  // A local preview stays with the note while the authorized drive is offline.
  fs.renameSync(primary, primary + "-offline");
  assert.deepEqual((await retainedStage("note")).sessionImages, [original]);
  assert.equal((await query(renderedNotes, "journal-notes")).journal.imageAccess, undefined);
  fs.renameSync(primary + "-offline", primary);
  // A changed source scope must still withhold an old snapshot.
  const access = sql(store, db => db.prepare("SELECT access_hash FROM ext_journal_snapshots").get().access_hash);
  sql(store, db => db.prepare("UPDATE ext_journal_snapshots SET access_hash='another-grant'").run());
  assert.equal((await retainedStage("note")).sessionImages, undefined);
  sql(store, db => db.prepare("UPDATE ext_journal_snapshots SET access_hash=?").run(access));
  if (process.platform === "darwin") {
    // Mount numbers can change across boots. A different volume must fail closed.
    sql(store, db => db.prepare("UPDATE ext_journal_image_directories SET device=device+1").run());
    assert((await query(renderedNotes,"journal-notes")).journal.imageAccess);
    sql(store, db => db.prepare("UPDATE ext_journal_image_directories SET file_identity='changed'").run());
    assert(!(await query(renderedNotes,"journal-notes")).journal.imageAccess);
  }
  // Explicitly selecting the same two legacy folders repairs their identities
  // without dropping the grant row (or cascading to the retained preview).
  sql(store, db => db.prepare("UPDATE ext_journal_image_directories SET device=-1,file_identity=NULL").run());
  sql(store, db => db.prepare("UPDATE ext_journal_image_folders SET device=-1,file_identity=NULL").run());
  assert(!(await query(renderedNotes,"journal-notes")).journal.imageAccess);
  await directory(renderedNotes,"journal-images",primary,200,true);
  await directory(renderedNotes,"journal-images",album,200,true,true);
  const repaired=(await query(renderedNotes,"journal-notes")).journal;
  assert(repaired.imageAccess && repaired.sendAuthorized && repaired.snapshotEnabled);
  assert.deepEqual(repaired.additionalImageDirectories, [album]);
  assert.deepEqual((await retainedStage("report")).sessionImages,[original]);
  assert.equal(stored(),1);
  // Install a newer signed renderer, then use its new digest for every
  // subsequent query and action. No new authorization or selection of folders.
  const previousDigest = renderedNotes.digest;
  renderedNotes = await install("activity-journal-renderer/package", (yaml) =>
    yaml.replace(/^(  version: \d+\.\d+\.)(\d+)$/m, (_, prefix, patch) =>
      prefix + (Number(patch) + 1)));
  assert.notEqual(renderedNotes.digest, previousDigest);
  const updated = (await query(renderedNotes, "journal-notes")).journal;
  assert(updated.sendAuthorized && updated.excerpts && !updated.diagnostics);
  assert.equal(updated.sendReview, repaired.sendReview);
  assert.equal(updated.storagePath, output);
  assert.equal(updated.imageDirectory, primary);
  assert.deepEqual(updated.additionalImageDirectories, [album]);
  assert(updated.snapshotEnabled && updated.imageAccess === repaired.imageAccess);
  for (const mode of ["note", "report"]) {
    assert.deepEqual((await retainedStage(mode)).sessionImages, [original]);
  }
  console.log("通过：同一发布者更新图文插件后保留发送范围、两个图片目录及原始快照");
  // The live preview is gone. Only a replay of its owner may reuse this
  // snapshot. The model still gets text alone and no other note gains it.
  journalPrompt = undefined;
  const rebuilt = await setJournal({kind:"regenerate-journal",noteId:snapshotId});
  assert(journalPrompt && !journalPrompt.includes(imagePath) && !journalPrompt.includes(original.jpeg));
  const rebuiltId = rebuilt.selectedNote.noteId;
  assert.notEqual(rebuiltId,snapshotId);
  assert.equal(stored(),2);
  for(const document of ["note","report"]) {
    const detail = (await documentQuery({noteId:rebuiltId,document})).journal.selectedNote;
    assert.deepEqual(detail.sessionImages,[original]);
  }
  assert.equal((await illustrated()).sessionImages, undefined);
  await setJournal({kind:"delete-journal-note",noteId:rebuiltId});
  assert.equal(stored(),1);
  assert.deepEqual((await retainedStage("note")).sessionImages, [original]);
  console.log("通过：重整只保留本篇可见的原始快照，图片未发给模型，删除新稿不影响原稿");
  const third = path.join(root, "another-project");
  fs.mkdirSync(third);
  await directory(renderedNotes, "journal-images", third, 200, true, true);
  assert.equal(stored(),1);
  assert.deepEqual((await retainedStage("note")).sessionImages, [original]);
  fs.writeFileSync(imagePath,photo);
  fs.utimesSync(imagePath,new Date(timestamp),new Date(timestamp));
  const daily = await setJournal({kind:"run-journal",cadence:"daily"});
  assert(journalPrompt.includes("日报回答") && !journalPrompt.includes("小时报帮你接着干"));
  assert.equal(daily.selectedNote.sessionImages,undefined, "日常轮询不返回图片数据");
  assert.equal(stored(),2);
  const dailyId = daily.selectedNote.noteId;
  const day = await documentQuery({noteId:dailyId,document:"report"});
  assert.equal(day.journal.selectedNote.sessionImages[0].jpeg,original.jpeg);
  await setJournal({kind:"delete-journal-note",noteId:dailyId});
  assert.equal(stored(),1);
  const periods = ["daily","weekly","monthly"];
  await setJournal({kind:"configure-journal", cadence:periods[0], schedules:periods, targetKind:"provider", targetId:saved.id});
  const configured = (await query(renderedNotes, "journal-notes")).journal;
  assert.deepEqual(configured.schedules, periods);
  assert(configured.sendAuthorized, "同一接收方更改周期后保留原授权");
  for (const [period, instruction] of [["weekly","周报跟踪"],["monthly","月报回看"]]) {
    journalPrompt = undefined;
    const current = await setJournal({kind:"run-journal",cadence:period});
    assert(journalPrompt.includes(instruction));
    assert(!journalPrompt.includes("日报回答") && !journalPrompt.includes(original.jpeg));
    const info = current.notes.find((n)=>n.noteId===current.selectedNote.noteId);
    assert.equal(info.cadence,period);
    assert(info.title.includes("截至"));
    assert.equal(new Date(info.windowStart).getHours(),0);
    assert.equal(period==="weekly" ? new Date(info.windowStart).getDay() : new Date(info.windowStart).getDate(),1);
    await setJournal({kind:"delete-journal-note",noteId:info.noteId});
  }
  assert.equal(sql(store, db => db.prepare("SELECT COUNT(last_window_end) AS n FROM ext_journal_schedules WHERE plugin_id=?").get(renderedNotes.pluginId).n),0);
  await setJournal({kind:"configure-journal", cadence:"manual", schedules:[], targetKind:"provider", targetId:saved.id});
  await setJournal({kind:"revoke-directory",purpose:"journal-images"});
  assert.equal(sql(store, db => db.prepare("SELECT COUNT(*) AS n FROM ext_journal_image_folders").get().n),0);
  assert.equal(stored(),0);
  assert.equal((await retainedStage("note")).sessionImages,undefined);
  console.log("通过：优先选择成果截图、生成时保留原版、旧笔记隔离、撤权清除快照");
  assert.equal((await illustrated()).sessionImages, undefined);
  assert.equal((await illustrated()).markdown, markdown);
  console.log("已验证声明式日报升级、目录授权继承、历史笔记隔离、会话配图及单独撤权");

  const beforeReplay = (await query(renderedNotes, "journal-notes")).journal;
  const originalWindow = beforeReplay.notes.find(n => n.noteId === noteId);
  journalPrompt = undefined;
  const replay = await setJournal({kind:"regenerate-journal", noteId});
  const copy = replay.notes.find(n => n.noteId === replay.selectedNote.noteId);
  assert.notEqual(copy.noteId, noteId);
  assert.notEqual(copy.relativePath, originalWindow.relativePath);
  // The fixture uses Z and the service serializes UTC as +00:00. Compare
  // the same instant without rounding away any submillisecond digits.
  const utc = value => value.replace(/Z$/, "+00:00");
  assert.equal(utc(copy.windowStart), utc(originalWindow.windowStart));
  assert.equal(utc(copy.windowEnd), utc(originalWindow.windowEnd));
  assert.equal(copy.cadence, originalWindow.cadence);
  assert(copy.timeLabel.endsWith(" · 重整"));
  assert.equal(replay.lastRunAt, beforeReplay.lastRunAt);
  assert.equal(replay.noteCount, beforeReplay.noteCount + 1);
  assert.equal((await illustrated()).markdown, markdown);
  assert(journalPrompt && !journalPrompt.includes("invalid.example") && !journalPrompt.includes(imagePath));
  const copyNote = (await documentQuery({noteId:copy.noteId, document:"note"})).journal.selectedNote;
  assert.deepEqual(copyNote.sessionDeliveries.map(d=>d.label).sort(),[commitUrl,"排序 预览.html","导出.xlsx"].sort());
  assert.equal(copyNote.sessionImages, undefined);
  console.log("通过：重整保留原文和定时进度，沿用原时段并遵守当前配图授权");

  const matches = sql(
    store,
    (db) =>
      db.prepare("SELECT main_store_id FROM platform_meta").get().main_store_id,
  );
  sql(store, (db) =>
    db.prepare("UPDATE platform_meta SET main_store_id=?").run(randomUUID()),
  );
  assert.equal((await catalog(board)).diagnostic, "invalid_record");
  assertIsolated(await externalCatalog(), "permission_denied");
  await api("/api/snapshot");
  sql(store, (db) =>
    db.prepare("UPDATE platform_meta SET main_store_id=?").run(matches),
  );
  fs.chmodSync(store, 0o644);
  try {
    assertIsolated(await externalCatalog(), "permission_denied");
    await change(other, "revoke-grants");
    await change(other, "remove");
  } finally {
    fs.chmodSync(store, 0o600);
  }
  const healthyDirectory = await externalCatalog();
  assert.equal(healthyDirectory.platform.ok, true);
  assert(healthyDirectory.platform.items.some((item) => item.digest === board.digest));
  assert(!healthyDirectory.general.items.some((item) => item.digest === other.digest));
  const prepared = await api("/api/iam", { kind: "prepare", recovery: false });
  const password = "fixture-plugin-platform-owner";
  await api("/api/iam", {
    kind: "initialize",
    operationId: prepared.operationId,
    username: "owner",
    displayName: "Platform Fixture",
    password,
  });
  assert.equal(version(main), 19);
  await api("/api/plugins/platform/contributions", undefined, 401);
  const owner = await api("/api/iam", {
    kind: "login",
    username: "owner",
    password,
  });
  const afterIam = await api(
    "/api/plugins/platform/contributions",
    undefined,
    200,
    owner.session,
  );
  assert(
    afterIam.items.some(
      (item) => item.digest === board.digest && item.diagnostic === null,
    ),
  );
  assert.equal(version(store), 10);
  console.log(
    "通过：签名、隔离、授权、CRUD、配额、引用索引、两种日志格式、目录项目与活动、正文分页与撤权、复合 Provider 目录与协议往返、主库身份校验",
  );
} finally {
  upstream?.close();
  if (child?.exitCode === null && child.signalCode === null) {
    child.kill("SIGINT");
    const timeout = setTimeout(() => child.kill("SIGKILL"), 6000);
    await exit.finally(() => clearTimeout(timeout));
  }
  fs.rmSync(root, { recursive: true, force: true });
}
