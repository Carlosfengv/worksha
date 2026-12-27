// Exercise the real sidecar with four synthetic clients and a loopback model fixture.
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { randomUUID } from "node:crypto";
import { once } from "node:events";
import { createServer } from "node:http";
import {
  copyFileSync,
  existsSync,
  mkdirSync,
  renameSync,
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
import { zstdCompressSync } from "node:zlib";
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
// TMPDIR can point to a managed scratch directory inside the checkout.
// Bound each synthetic project so discovery never selects the host repository.
for (const dir of [project, other]) mkdirSync(path.join(dir, ".git"));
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
// The native watcher can hold a read lock during a simulated client write.
const openSessionDatabase = () =>
  new DatabaseSync(path.join(open, "opencode.db"), { timeout: 5000 });
const db = openSessionDatabase();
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
// Isolate a single repository-backed topic in the second fixture project.
async function projectMaintenance(prompts) {
  const file = path.join(other, "src/billing.ts");
  const fixture = path.join(codex, "rollout-maintenance.jsonl");
  const quote = "Billing 账单默认使用 USD，统一在 billing.ts 设置";
  mkdirSync(path.dirname(file), { recursive: true });
  writeFileSync(path.join(other, ".git/HEAD"), "ref: refs/heads/main\n");
  writeFileSync(file, 'export const billingCurrency = "USD";\n');
  const messages = structuredClone(rollout);
  messages[0].payload = {
    id: "maintenance",
    cwd: other,
    git: { branch: "main" },
  };
  messages[1].payload.content[0].text = quote;
  writeFileSync(
    fixture,
    messages.map((r) => JSON.stringify(r)).join("\n") + "\n",
  );
  const { scope, data } = await sources(6);
  const projectId = data.items.find(
    (s) => s.project === "beta" && s.agent === "codex",
  ).projectId;
  const options = async () => (await memory({ action: "automation" })).data;
  const config = {
    projectId,
    agents: ["codex"],
    organizer: (await options()).services[0].id,
    recipients: [],
    confirmedOnly: true,
    backfill: true,
    verifyProject: true,
    maintainProject: true,
  };
  await memory({ action: "configure", config }, scope);
  const settled = async (count) => {
    for (let n = 0; n < 100; n++) {
      const rule = (await options()).rules.find(
        (r) => r.projectId === projectId,
      );
      if (rule.history?.checks === count && !rule.history.checking) return rule;
      await delay(150);
    }
    throw Error("project verification stalled");
  };
  const first = await settled(1);
  const read = async () => {
    const { id, revision } = (
      await memory({ action: "list", query: "" })
    ).data.items.find((t) => t.title === "Billing 币种");
    return (await memory({ action: "read", id, revision }, scope)).data
      .projectFacts;
  };
  const initial = await read();
  assert.equal(initial.relation, "supported");
  assert.deepEqual(initial.conditions, [
    { source: 1, text: 'billingCurrency = "USD"' },
  ]);
  assert.equal(initial.exceptions, undefined);
  const count = prompts.length;
  writeFileSync(file, 'export const billingCurrency = "EUR";\n');
  assert.deepEqual(await read(), { relation: "stale" });
  const check = { action: "check", projectId, expected: first.id };
  await memory(check, scope);
  assert.equal((await settled(2)).history.rechecks, 1);
  assert.equal(prompts.length, count + 1);
  assert.match(prompts.at(-1), /项目事实核验/);
  const latest = await read();
  assert.equal(latest.relation, "conflict");
  assert.equal(latest.conditions, undefined);
  assert.match(latest.sources[0].text, /EUR/);
  await memory(check, scope);
  await delay(1500);
  assert.equal(prompts.length, count + 1);
  // This response will already be obsolete when the server receives it.
  writeFileSync(file, 'export const billingCurrency = "CAD";\n');
  await memory(check, scope);
  let discarded;
  for (let i = 0; i < 90; i++) {
    const rule = (await options()).rules.find((r) => r.projectId === projectId);
    if (rule.status.includes("已丢弃旧回复")) {
      discarded = rule;
      break;
    }
    await delay(150);
  }
  assert.equal(discarded?.history?.interrupted, false);
  assert.equal(discarded.history.checks, 2);
  assert.deepEqual(await read(), { relation: "stale" });
  await memory(check, scope);
  assert.equal((await settled(3)).history.rechecks, 2);
  assert.equal((await read()).relation, "supported");
  // A one-off verification must not gain ongoing permission by reuse.
  const once = { ...config, maintainProject: false };
  await memory(
    { action: "configure", config: once, expected: first.id },
    scope,
  );
  const old = await settled(3);
  const before = prompts.length;
  writeFileSync(file, 'export const billingCurrency = "EUR";\n');
  await memory({ ...check, expected: old.id }, scope);
  await delay(1800);
  assert.equal(prompts.length, before);
  assert.deepEqual(await read(), { relation: "stale" });
  await memory({ ...check, expected: old.id, action: "pause" }, scope);
  assert.deepEqual(await read(), { relation: "paused" });
  const { id, revision } = (
    await memory({ action: "list", query: "" })
  ).data.items.find((t) => t.title === "Billing 币种");
  await memory({ action: "forget", id, revision }, scope);
  renameSync(fixture, path.join(root, "maintenance.jsonl"));
  await sources();

  // Reread an authorized archive after appending one message. Only that
  // message is selectable. A second session revises the same named setting.
  const archive = fixture + ".zst";
  const second = path.join(codex, "rollout-followup.jsonl.zst");
  const pack = (target, id, turns) => {
    const meta = structuredClone(messages[0]);
    meta.payload.id = id;
    const rows = turns.map(([text, seconds]) => {
      const row = structuredClone(messages[1]);
      row.payload.id = id + "-" + seconds;
      row.payload.content[0].text = text;
      row.timestamp = new Date(instant - 100000 + seconds * 1000).toISOString();
      return row;
    });
    writeFileSync(
      target,
      zstdCompressSync(
        Buffer.from(
          [meta, ...rows].map((r) => JSON.stringify(r)).join("\n") + "\n",
        ),
      ),
    );
  };
  const previous = ["Billing currency uses USD", 1];
  const run = async (expected, n, turns, reused) => {
    const fresh = await sources(n);
    const start = prompts.length;
    await memory({ action: "configure", config, expected }, fresh.scope);
    for (let attempt = 0; attempt < 120; attempt++) {
      const current = (await options()).rules.find(
        (r) => r.projectId === projectId,
      );
      const h = current.history;
      if (
        h?.turns === turns &&
        !h.pending &&
        !h.checking &&
        !h.grouping &&
        !h.interrupted
      ) {
        assert.equal(h.reused, reused);
        const batches = prompts
          .slice(start)
          .filter((p) => p.includes("· 项目历史"));
        assert.equal(batches.length, 1);
        const selectable = JSON.parse(batches[0].split("\n").at(-1)).turns;
        assert.equal(selectable.length, 1);
        const matches = (
          await memory({ action: "list", query: "" })
        ).data.items.filter((t) => t.title === "Billing currency");
        assert.equal(matches.length, 1);
        const { id, revision } = matches[0];
        const { task, amendments } = (
          await memory({ action: "read", id, revision }, fresh.scope)
        ).data;
        assert.equal(task.entries.length, turns);
        return {
          id,
          revision,
          identity: task.topic.identity,
          expected: current.id,
          selected: selectable[0].user,
          amendments,
          scope: fresh.scope,
        };
      }
      await delay(125);
    }
    throw Error("incremental knowledge did not settle");
  };
  pack(archive, "settings", [previous]);
  const paused = (await options()).rules.find((r) => r.projectId === projectId);
  const initialRule = await run(paused.id, 6, 1, 0);
  assert.match(initialRule.identity, /^[0-9a-f]{64}$/);
  pack(archive, "settings", [previous, ["Billing currency changed to EUR", 2]]);
  const appended = await run(initialRule.expected, 6, 2, 1);
  assert.equal(appended.selected, "Billing currency changed to EUR");
  pack(second, "followup", [["Billing currency changed to GBP", 3]]);
  const revised = await run(appended.expected, 7, 3, 2);
  assert.equal(revised.selected, "Billing currency changed to GBP");
  assert.equal(revised.id, initialRule.id);
  assert.equal(revised.identity, initialRule.identity);
  assert.ok(revised.revision > appended.revision);
  assert.equal(revised.amendments.length, 2);
  await memory(
    { action: "pause", projectId, expected: revised.expected },
    revised.scope,
  );
  await memory(
    { action: "forget", id: revised.id, revision: revised.revision },
    revised.scope,
  );
  renameSync(archive, path.join(root, "settings.jsonl.zst"));
  renameSync(second, path.join(root, "followup.jsonl.zst"));
  await sources();
  console.log(
    "PASS compressed history, incremental append, stable identity and cross-session revisions",
  );
  console.log(
    "PASS project recheck, no replay, stale reply discarded, one-off grants and pause enforced",
  );
}
// A Claude Code decision and current guide are the evidence. The OpenCode
// row is written separately, like a native client completing a routed request.
async function checkAnswer(query, serviceId, baseline) {
  const cwd = path.join(home, "answer-check");
  const fixture = path.join(claude, "layout.jsonl");
  const guide = path.join(cwd, "docs/view.md");
  mkdirSync(path.dirname(guide), { recursive: true });
  mkdirSync(path.join(cwd, ".git"));
  writeFileSync(path.join(cwd, ".git/HEAD"), "ref: refs/heads/main\n");
  const rules = [
    "# 列表分栏",
    "1. 纯列表 --scroll body 列表占满正文宽度。工具栏和列值无需单独建栏。",
    "2. 列表带独立字段 --scroll columns。xl 起左栏 18rem，右侧列表占满余宽，两栏独立滚动。窄屏先列表再详情，共用 PageBody 滚动。保留数字 0。字段属于当前页签。禁止直接复用基本信息。",
    "3. 列表行或 Empty。空列表仍可有独立字段。加载失败不能当作空数据。",
  ].join("\n");
  writeFileSync(guide, rules);
  writeFileSync(
    fixture,
    JSON.stringify({
      type: "user",
      uuid: "layout-user",
      sessionId: "layout",
      gitBranch: "main",
      cwd,
      timestamp: new Date().toISOString(),
      message: {
        role: "user",
        content:
          "列表分栏按 docs/view.md 处理，纯列表单栏，列表带独立字段时才分栏。",
      },
    }) + "\n",
  );
  const { scope, data } = await sources(baseline + 1);
  const projectId = data.items.find(
    (s) => s.project === "answer-check",
  ).projectId;
  const config = {
    projectId,
    agents: ["claude", "opencode"],
    organizer: serviceId,
    recipients: [serviceId],
    confirmedOnly: true,
    backfill: true,
    verifyProject: true,
    deriveProject: true,
  };
  await memory({ action: "configure", config }, scope);
  let rule;
  for (let n = 0; n < 100; n++) {
    rule = (await memory({ action: "automation" })).data.rules.find(
      (r) => r.projectId === projectId,
    );
    if (rule.history?.checks && !rule.history.checking) break;
    await delay(150);
  }
  assert.equal(rule.history?.checks, 1, rule.status);
  const question =
    "甲有独立字段，列表成功返回 []。乙只有表头，列表请求失败。分别给出宽屏、窄屏分栏与滚动。";
  const write = (role, text) => {
    const db = openSessionDatabase();
    const at = Date.now();
    try {
      if (role === "user")
        db.prepare(
          "INSERT INTO session VALUES('ses_layout','Layout',?,'1.18.15',?,?)",
        ).run(cwd, at, at);
      else
        db.prepare(
          "UPDATE session SET time_updated=? WHERE id='ses_layout'",
        ).run(at);
      db.prepare("INSERT INTO message VALUES(?,'ses_layout',?,?,?)").run(
        "layout-" + role,
        at,
        at,
        JSON.stringify({
          role,
          ...(role === "assistant"
            ? {
                parentID: "layout-user",
                modelID: "memory",
                time: { completed: at },
              }
            : {}),
        }),
      );
      db.prepare("INSERT INTO part VALUES(?,?,'ses_layout',?,?,?)").run(
        "p-layout-" + role,
        "layout-" + role,
        at,
        at,
        JSON.stringify({ type: "text", text }),
      );
    } finally {
      db.close();
    }
  };
  write("user", question);
  const native = await sources(baseline + 2);
  const sessionId = native.data.items.find(
    (s) => s.projectId === projectId && s.agent === "opencode",
  ).id;
  const wire = await query("ses_layout", question);
  assert.match(wire, /项目条件核对/);
  assert.doesNotMatch(wire, /docs\/view|按 docs/);
  const review = async () =>
    (await memory({ action: "sessionActivity", sessionId })).data.usage
      ?.answerCheck;
  assert.equal((await review())?.status, "pending");
  write("assistant", "甲宽屏单栏。乙宽屏单栏，列表请求失败。PRIVATE_ANSWER");
  let answer;
  for (let n = 0; n < 30; n++) {
    await sources(baseline + 2);
    answer = await review();
    if (answer?.status === "conflict") break;
    await delay(150);
  }
  assert.equal(answer?.status, "conflict", JSON.stringify(answer));
  assert.deepEqual(answer.differences, [
    { label: "甲 · 宽屏布局", expected: "两栏", observed: "单栏" },
  ]);
  assert.match(answer.lines[0], /18rem/);
  assert.equal(answer.sources[0].path, "docs/view.md");
  assert.ok(answer.questionEventId && answer.answerEventId);
  assert.doesNotMatch(JSON.stringify(answer), /PRIVATE_ANSWER/);
  writeFileSync(guide, rules.replace("18rem", "20rem"));
  assert.deepEqual(await review(), { status: "stale" });
  writeFileSync(guide, rules);
  await memory({ action: "pause", projectId, expected: rule.id }, native.scope);
  assert.ok(!(await review())?.lines);
  const task = (await memory({ action: "list", query: "" })).data.items.find(
    (t) => t.title === "列表分栏",
  );
  await memory(
    { action: "forget", id: task.id, revision: task.revision },
    native.scope,
  );
  assert.equal(await review(), undefined);
  renameSync(fixture, path.join(root, "layout.jsonl"));
  const db = openSessionDatabase();
  db.exec(
    "DELETE FROM part WHERE session_id='ses_layout'; DELETE FROM message WHERE session_id='ses_layout'; DELETE FROM session WHERE id='ses_layout'",
  );
  db.close();
  await sources(baseline);
  console.log(
    "PASS Claude Code guide to OpenCode answer, conflict, changed file, pause and forget",
  );
}

async function automation(projectId) {
  const calls = [],
    prompts = [];
  const dynamic = process.env.WORKSHA_MEMORY_FIXED !== "1";
  const foreground = Promise.withResolvers();
  const idle = Promise.withResolvers();
  let refused = 0;
  let broken = false,
    hold = false,
    release;
  const upstream = createServer(async (req, res) => {
    let raw = "";
    for await (const chunk of req) raw += chunk;
    const body = JSON.parse(raw);
    const content = body.messages?.[0]?.content;
    if (content === "foreground test turn") {
      foreground.resolve();
      await idle.promise;
    }
    let text = "OK";
    if (
      body.model === "primary" &&
      JSON.stringify(body).includes("Worksha task memory v1")
    ) {
      refused++;
      res.writeHead(429, { "Content-Type": "application/json" });
      res.end(
        JSON.stringify({
          type: "error",
          error: { type: "rate_limit_error", message: "test" },
        }),
      );
      return;
    }
    if (
      typeof content === "string" &&
      content.startsWith("Worksha task memory v1 · 项目历史")
    ) {
      prompts.push(content);
      const { turns } = JSON.parse(content.split("\n").at(-1));
      assert.equal(turns.length, 1);
      const layout = turns[0].user.includes("列表分栏");
      text = JSON.stringify({
        topics: [
          {
            title: layout ? "列表分栏" : "Billing 币种",
            kind: "decision",
            field: layout ? "独立字段" : "币种",
            summary: layout ? "列表带独立字段时才分栏" : "默认 USD",
            n: 1,
            quote: turns[0].user,
          },
        ],
      });
    } else if (
      typeof content === "string" &&
      content.startsWith("Worksha task memory v1 · 跨会话归并")
    ) {
      prompts.push(content);
      const layout = content.includes("列表分栏");
      text = JSON.stringify({
        groups: [
          {
            title: layout ? "列表分栏" : "Billing 币种",
            summary: layout ? "列表带独立字段时才分栏" : "默认 USD",
            kind: "knowledge",
            ids: [1],
          },
        ],
      });
    } else if (
      typeof content === "string" &&
      content.startsWith("Worksha task memory v1 · 项目事实核验")
    ) {
      prompts.push(content);
      const { evidence } = JSON.parse(content.split("\n").at(-1));
      if (evidence.some(([, name]) => name === "docs/view.md")) {
        text = JSON.stringify({
          relation: "supported",
          finding: "列表带独立字段时分栏",
          refs: evidence
            .filter(([, name]) => name === "docs/view.md")
            .map(([id]) => id),
        });
      } else {
        const [id, , , code] = evidence.find(
          ([, name]) => name === "src/billing.ts",
        );
        if (code.includes("CAD")) {
          writeFileSync(
            path.join(other, "src/billing.ts"),
            'export const billingCurrency = "USD";\n',
          );
        }
        const conflict = code.includes("EUR");
        text = JSON.stringify({
          relation: conflict ? "conflict" : "supported",
          finding: conflict ? "文件使用 EUR" : "文件使用 USD",
          refs: [id],
          conditions: [
            { source: id, text: 'billingCurrency = "USD"' },
            { source: id, text: "用户未要求的适用范围" },
          ],
          exceptions: [{ source: id, text: "除非用户主动关闭" }],
        });
      }
    } else if (
      typeof content === "string" &&
      content.startsWith("Worksha task memory v1")
    ) {
      prompts.push(content);
      if (hold)
        await new Promise((resolve) => {
          release = resolve;
        });
      const items = JSON.parse(content.split("\n").at(-1));
      const explicit = items.find((row) => row.text.includes("北辰图纸归档"));
      const standing = items.find((row) =>
        row.text.includes("海棠报表归档统一采用"),
      );
      const pending = items.find((row) =>
        row.text.includes("海棠报表归档的跨日测试"),
      );
      const goal =
        items.find((i) => i.text.includes("请导出账单")) ??
        items.find((i) => i.text.includes("时区边界"));
      const decision =
        items.find((i) => i.text.includes("改为 JSON")) ??
        items.find((i) => i.text.includes("只允许导出"));
      text = JSON.stringify({
        tasks:
          standing && pending
            ? [
                {
                  title: "海棠报表归档",
                  // Deliberately misclassify progress, and give both excerpts the same
                  // field name. A local scope check must precede field resolution.
                  items: [
                    {
                      n: standing.n,
                      kind: "decision",
                      facts: [{ field: "格式", quote: "采用 CSV 格式" }],
                    },
                    {
                      n: pending.n,
                      kind: "decision",
                      facts: [{ field: "格式", quote: "跨日测试" }],
                    },
                  ],
                },
              ]
            : explicit
              ? [
                  {
                    title: explicit.text.includes("SVG")
                      ? "北辰图纸归档"
                      : "图纸归档",
                    items: [
                      {
                        n: explicit.n,
                        kind: "decision",
                        facts: explicit.text.includes("SVG")
                          ? [
                              { field: "格式", quote: "采用 SVG 格式" },
                              { field: "批次代号", quote: "PRESERVE-4" },
                            ]
                          : [{ field: "格式", quote: explicit.text }],
                      },
                    ],
                  },
                ]
              : [
                  {
                    title: "自动账单任务",
                    concepts: ["invoice export", "票据下载"],
                    items: [
                      {
                        n: broken ? 12345 : goal?.n,
                        kind: "goal",
                        facts: [
                          { field: "目标", quote: goal?.text.split(" ")[0] },
                        ],
                      },
                      {
                        n: decision?.n,
                        kind: "decision",
                        facts: [{ field: "格式", quote: decision?.text }],
                      },
                    ],
                  },
                ],
      });
    } else calls.push(body);
    res.writeHead(200, { "Content-Type": "application/json" });
    res.end(
      JSON.stringify({
        id: "msg_" + randomUUID(),
        type: "message",
        role: "assistant",
        model: body.model,
        content: [{ type: "text", text }],
        stop_reason: "end_turn",
        usage: { input_tokens: 30, output_tokens: 8 },
      }),
    );
  });
  await new Promise((resolve) => upstream.listen(0, "127.0.0.1", resolve));
  try {
    const provider = {
      id: "custom-" + randomUUID(),
      name: "Fixture",
      model: "memory",
      models: ["memory"],
      vendor: "custom",
      protocol: "messages",
      endpoint: "http://127.0.0.1:" + upstream.address().port,
      configured: true,
      credentialRef: null,
      credentialLabel: null,
      revision: 0,
      category: "local",
    };
    await api("/api/providers", provider, 200, "PUT");
    assert.equal(
      (
        await api("/api/providers/" + provider.id + "/verify", {
          expectedRevision: 1,
          model: provider.model,
        })
      ).state,
      "verified",
    );
    const model = {
      id: randomUUID(),
      name: "Assistant",
      providerId: provider.id,
      model: provider.model,
      capabilities: {
        contextWindow: 48000,
        maxOutputTokens: 4096,
        tools: true,
        thinking: false,
        inputModalities: ["text"],
      },
    };
    const primary = {
      ...model,
      id: randomUUID(),
      model: "primary",
      name: "Primary",
    };
    if (dynamic) {
      const credential = await api("/api/provider-credentials", {
        operationId: randomUUID(),
        label: "Isolated primary",
        secret: randomUUID(),
      });
      primary.providerId = "custom-" + randomUUID();
      await api(
        "/api/providers",
        {
          ...provider,
          id: primary.providerId,
          name: "Rate limited",
          model: primary.model,
          models: [primary.model],
          credentialRef: credential.credentialRef,
          credentialLabel: credential.credentialLabel,
        },
        200,
        "PUT",
      );
      assert.equal(
        (
          await api("/api/providers/" + primary.providerId + "/verify", {
            expectedRevision: 1,
            model: primary.model,
          })
        ).state,
        "verified",
      );
    }
    const service = await api(
      "/api/model-services",
      {
        id: randomUUID(),
        revision: 0,
        name: "Accounts",
        defaultModelId: dynamic ? primary.id : model.id,
        models: dynamic ? [primary, model] : [model],
        routingPolicy: { enabled: dynamic },
      },
      200,
      "PUT",
    );
    const agentId = "opencode";
    const source = (await api("/api/provider-status")).configs.find(
      (c) => c.agentId === agentId,
    );
    const plan = await api("/api/model-service-connections", {
      agentId,
      expectedRevision: source.revision,
      serviceId: service.id,
      expectedServiceRevision: service.revision,
    });
    await api("/api/provider-switches/" + plan.id + "/apply", {});
    const local = JSON.parse(
      readFileSync(path.join(home, ".config/opencode/opencode.json"), "utf8"),
    );
    const route = local.provider[local.model.split("/")[0]].options;
    const query = async (sessionId, content, prior) => {
      const reply = await fetch(route.baseURL + "/messages", {
        method: "POST",
        headers: {
          authorization: "Bearer " + route.apiKey,
          "content-type": "application/json",
          "x-opencode-session": sessionId,
        },
        body: JSON.stringify({
          model: "local-agent-default",
          max_tokens: 80,
          messages: [
            ...(prior
              ? [
                  { role: "user", content: prior },
                  { role: "assistant", content: "收到" },
                ]
              : []),
            { role: "user", content },
          ],
        }),
      });
      assert.equal(reply.status, 200, await reply.text());
      return JSON.stringify(calls.at(-1));
    };
    const hermesSource = (await api("/api/provider-status")).configs.find(
      (c) => c.agentId === "hermes",
    );
    const hermesPlan = await api("/api/model-service-connections", {
      agentId: "hermes",
      expectedRevision: hermesSource.revision,
      serviceId: service.id,
      expectedServiceRevision: service.revision,
    });
    await api("/api/provider-switches/" + hermesPlan.id + "/apply", {});
    const yaml = readFileSync(path.join(hermes, "config.yaml"), "utf8");
    const base = yaml.match(/^\s{2}base_url:\s*"([^"]+)"/m)[1];
    const key = yaml.match(/^\s{4}api_key:\s*"([^"]+)"/m)[1];
    const queryHermes = async () => {
      const reply = await fetch(base + "/chat/completions", {
        method: "POST",
        headers: {
          authorization: "Bearer " + key,
          "content-type": "application/json",
          "x-hermes-session-id": "h1",
        },
        body: JSON.stringify({
          model: "local-agent-default",
          max_tokens: 80,
          messages: [{ role: "user", content: "继续导出账单" }],
        }),
        signal: AbortSignal.timeout(10000),
      });
      assert.equal(reply.status, 200, await reply.text());
      return JSON.stringify(calls.at(-1));
    };
    const get = () => memory({ action: "automation" });
    const view = await get();
    assert.equal(view.data.services.length, 1);
    assert(view.data.services[0].agents.includes("opencode"));
    const detected = view.data.projects.find((p) => p.id === projectId);
    assert(detected.observed.includes("claude"));
    assert(detected.observed.includes("opencode"));
    const op = (
      await memory({ action: "sources", query: "", projectId })
    ).data.items.find((s) => s.agent === "opencode");
    const context = async () =>
      (await memory({ action: "automation", sessionId: op.id })).data.session;
    const activity = async (sessionId = op.id) =>
      (await memory({ action: "sessionActivity", sessionId })).data;
    assert.deepEqual(await activity(), await context());
    assert.equal((await activity()).command, null);
    await memory({ action: "sessionActivity", sessionId: op.id }, "stale", 409);
    await memory(
      { action: "sessionActivity", sessionId: "unobserved" },
      undefined,
      409,
    );
    assert.equal((await context()).source.projectId, projectId);
    assert.equal((await context()).usage, null);
    if (dynamic)
      assert.match(view.data.services[0].label, /动态路由.*primary.*memory/);
    assert.equal(view.data.rules.length, 0);
    const config = {
      projectId,
      agents: ["claude", "opencode", "hermes"],
      organizer: view.data.services[0].id,
      recipients: [view.data.services[0].id],
    };
    const configure = (expected) =>
      memory({ action: "configure", config, expected }, view.scope);
    const wait = async (pattern) => {
      let rule;
      for (let tries = 0; tries < 80; tries++) {
        rule = (await get()).data.rules[0];
        if (pattern.test(rule.status)) return rule;
        await delay(150);
      }
      throw Error("automation did not finish: " + rule?.status);
    };
    assert.equal(prompts.length, 0);
    // Translating older titles requires both history access and a recipient.
    for (const flags of [
      { futureOnly: true },
      { futureOnly: false, recipients: [] },
    ]) {
      await memory(
        {
          action: "configure",
          config: { ...config, ...flags, expandTitles: true },
        },
        view.scope,
        400,
      );
    }
    await memory(
      {
        action: "configure",
        config: {
          ...config,
          futureOnly: false,
          confirmedOnly: true,
          backfill: true,
          maintainProject: true,
          verifyProject: false,
        },
      },
      view.scope,
      400,
    );
    // Access to historical conversations alone cannot send working-tree text.
    for (const flags of [
      { confirmedOnly: true, backfill: false },
      { confirmedOnly: false, backfill: true },
      { confirmedOnly: true, backfill: true, futureOnly: true },
    ]) {
      await memory(
        {
          action: "configure",
          config: { ...config, ...flags, verifyProject: true },
        },
        view.scope,
        400,
      );
    }
    // The new policy must not silently opt an older or broader grant in.
    for (const flags of [
      { confirmedOnly: true, futureOnly: false },
      { confirmedOnly: false, futureOnly: true },
    ]) {
      await memory(
        {
          action: "configure",
          config: { ...config, ...flags, autoDecisions: true },
        },
        view.scope,
        400,
      );
    }
    assert.equal((await get()).data.rules.length, 0);
    for (const opts of [
      { autoDecisions: false },
      { autoDecisions: true, recipients: [] },
    ]) {
      await memory(
        {
          action: "configure",
          config: {
            ...config,
            futureOnly: true,
            confirmedOnly: true,
            chatCommands: true,
            ...opts,
          },
        },
        view.scope,
        400,
      );
    }
    await memory(
      {
        action: "configure",
        config: { ...config, futureOnly: true, confirmedOnly: true },
      },
      view.scope,
    );
    const initialRule = await wait(/没有待整理/);
    assert.equal(
      prompts.length,
      0,
      "opening a project must not send earlier conversations",
    );
    if (dynamic) {
      const denied = await fetch(route.baseURL + "/messages", {
        method: "POST",
        headers: {
          authorization: "Bearer invalid",
          "content-type": "application/json",
        },
        body: "{}",
      });
      assert.equal(denied.status, 401);
      // Force more turns than the shared blocking pool can handle. The
      // gateway must queue them without losing authentication or replaying.
      const writer = new DatabaseSync(path.join(data, "local-agent.sqlite3"), {
        timeout: 5000,
      });
      const sessions = writer.prepare(
        "SELECT count(DISTINCT session) AS n FROM gateway_route_leases WHERE trusted=1",
      );
      const before = sessions.get().n;
      const start = calls.length;
      writer.exec("BEGIN IMMEDIATE");
      const burst = Promise.allSettled(
        Array.from({ length: 48 }, async (_, n) => {
          await delay(n * 14);
          // OpenCode accepts only alphanumerics after the ses_ prefix.
          await query("ses_burst" + n, "route contention " + n);
        }),
      );
      try {
        await delay(1850);
        writer.exec("ROLLBACK");
        for (const turn of await burst) {
          if (turn.status === "rejected") throw turn.reason;
        }
        assert.equal(calls.length - start, 48);
        assert.equal(sessions.get().n - before, 48);
      } finally {
        writer.close();
      }
      console.log(
        "PASS 48 distinct sessions under writer contention, no replay",
      );
    }
    // Give the foreground request its own lease. The subsequent fallback
    // fixture must still start a fresh turn after the primary cools down.
    const activeQuery = query("ses_foreground", "foreground test turn");
    try {
      await Promise.race([
        foreground.promise,
        activeQuery.then(() => assert.fail("foreground gate was bypassed")),
        delay(5000).then(() => assert.fail("foreground request missing")),
      ]);
      await configure(initialRule.id);
      const expected = (await get()).data.rules[0].id;
      await Promise.all(
        Array.from({ length: 12 }, () =>
          memory({ action: "check", projectId, expected }, view.scope),
        ),
      );
      await delay(750);
      assert.equal(prompts.length, 0);
      assert.equal(refused, 0);
    } finally {
      idle.resolve();
      await activeQuery;
    }
    const rule = await wait(/已整理 1 项/);
    assert.equal(prompts.length, 1);
    console.log(
      "PASS twelve concurrent checks waited for active chat and coalesced into one batch",
    );
    assert.doesNotMatch(
      prompts[0],
      /samplecredential|private-project|不要修改原始账单|之前的交接/,
    );
    const list = async () =>
      (await memory({ action: "list", query: "" })).data.items;
    const task = (await list())[0];
    assert(task.automatic);
    if (dynamic) {
      assert.equal(refused, 1);
      const recent = await api("/api/requests");
      const rows = Array.isArray(recent)
        ? recent
        : (recent.items ?? recent.requests ?? []);
      const successful = rows.find(
        (r) => r.agentId === "task-memory" && r.httpStatus === 200,
      );
      assert.equal(successful?.routing?.service?.modelId, model.id);
      assert.equal(successful?.routing?.service?.attempt, 2);
      assert.doesNotMatch(
        JSON.stringify(successful),
        /Worksha task memory v1|请导出账单/,
      );
    }
    assert.equal(
      (await memory({ action: "list", query: "票据下载" })).data.items.length,
      1,
    );
    const shortQuery = "Resume the invoices";
    assert.equal(
      (await memory({ action: "list", query: shortQuery })).data.items.length,
      1,
    );
    assert.match(
      await query("ses_one", shortQuery),
      /Worksha 历史参考.*请导出账单/s,
    );
    assert.doesNotMatch(
      await query("ses_one", "Export my travel photos"),
      /Worksha 历史参考/,
    );
    const receipt = (await context()).usage;
    assert.equal(receipt.id, task.id);
    assert.deepEqual((await activity()).usage, receipt);
    assert(receipt.references.length > 0);
    assert(
      receipt.references.every(
        (r) => r.sessionId !== op.id && r.eventId && r.agent,
      ),
    );
    assert.match(receipt.text, /请导出账单/);
    assert.equal(receipt.feedback, "neutral");
    const vote = {
      action: "feedback",
      sessionId: op.id,
      id: receipt.id,
      revision: receipt.revision,
      at: receipt.at,
      previous: "neutral",
      rating: "irrelevant",
    };
    await memory(vote, undefined, 409);
    await memory({ ...vote, revision: receipt.revision + 1 }, view.scope, 409);
    await memory({ ...vote, at: "stale" }, view.scope, 409);
    await memory(vote, view.scope);
    await memory(vote, view.scope, 409);
    assert.equal((await activity()).usage.feedback, "irrelevant");
    const history = async () =>
      (
        await memory(
          { action: "read", id: receipt.id, revision: receipt.revision },
          view.scope,
        )
      ).data.feedback;
    const first = (await history())[0];
    const savedVotes = (id) => {
      const store = new DatabaseSync(path.join(data, "local-agent.sqlite3"), {
        readOnly: true,
      });
      try {
        return store
          .prepare(
            "SELECT count(*) n FROM task_memory_feedback WHERE task_id=?",
          )
          .get(id).n;
      } finally {
        store.close();
      }
    };
    const markHelpful = async (sessionId) => {
      const v = (await activity(sessionId)).usage;
      assert.equal(v.feedback, "neutral");
      await memory(
        {
          ...vote,
          sessionId,
          id: v.id,
          revision: v.revision,
          at: v.at,
          rating: "helpful",
        },
        view.scope,
      );
      assert.equal(savedVotes(v.id), 1);
    };
    assert.equal(first.rating, "irrelevant");
    assert.ok(first.token);
    assert.equal(first.token, (await activity()).usage.feedbackToken);
    const checkIndependentFeedback = async () => {
      const before = await history();
      const usage = (await activity()).usage;
      for (const unrelated of [true, false]) {
        await memory(
          {
            action: "markUnrelated",
            sessionId: op.id,
            id: receipt.id,
            revision: receipt.revision,
            at: receipt.at,
            unrelated,
          },
          view.scope,
        );
        assert.deepEqual((await activity()).usage, { ...usage, unrelated });
        assert.deepEqual(await history(), before);
      }
    };
    await checkIndependentFeedback();
    const clear = {
      action: "clearFeedback",
      id: receipt.id,
      revision: receipt.revision,
      token: first.token,
    };
    await memory(clear, undefined, 409);
    assert.doesNotMatch(await query("ses_one", shortQuery), /Worksha 历史参考/);
    await memory(
      {
        ...vote,
        previous: "irrelevant",
        rating: "helpful",
        token: first.token,
      },
      view.scope,
    );
    assert.equal((await activity()).usage.feedback, "helpful");
    await checkIndependentFeedback();
    await memory(clear, view.scope, 409);
    await memory(
      { ...vote, previous: "helpful", rating: "neutral", token: first.token },
      view.scope,
      409,
    );
    await memory(
      {
        ...vote,
        previous: "helpful",
        rating: "neutral",
        token: (await activity()).usage.feedbackToken,
      },
      view.scope,
    );
    assert.deepEqual(await history(), []);
    await memory(vote, view.scope);
    await memory({ ...clear, token: (await history())[0].token }, view.scope);
    assert.deepEqual(await history(), []);
    assert.deepEqual((await activity()).usage, receipt);
    assert.doesNotMatch(
      await query("ses_one", "临时会话：继续导出账单"),
      /Worksha 历史参考/,
    );
    const paraphrase = await query("ses_one", "Resume the invoice export");
    assert.match(paraphrase, /Worksha 历史参考.*请导出账单/s);
    await memory(vote, view.scope, 409);
    assert.doesNotMatch(paraphrase, /票据下载/);
    if (dynamic) assert.equal(calls.at(-1).model, "memory");
    assert.match(prompts[0], /时区边界/);
    const relevant = await query("ses_one", "继续导出账单，检查跨日结果");
    assert.match(relevant, /Worksha 历史参考/);
    assert.match(relevant, /请导出账单/);
    assert.doesNotMatch(relevant, /samplecredential|CSV|已经完成/);
    assert.doesNotMatch(
      await query("ses_other", "继续导出账单"),
      /Worksha 历史参考/,
    );
    assert.doesNotMatch(
      await query("ses_one", "调整首页按钮颜色"),
      /Worksha 历史参考/,
    );
    assert.match(await queryHermes(), /Worksha 历史参考.*请导出账单/s);
    const profile = path.join(hermes, "profiles", "duplicate");
    mkdirSync(profile, { recursive: true });
    const duplicate = path.join(profile, "state.db");
    copyFileSync(path.join(hermes, "state.db"), duplicate);
    const alternate = new DatabaseSync(duplicate);
    alternate.prepare("UPDATE sessions SET cwd = ?").run(other);
    alternate.close();
    await sources(6);
    assert.doesNotMatch(
      await queryHermes(),
      /Worksha 历史参考/,
      "ambiguous Hermes native id must not select a project",
    );
    assert.equal((await get()).data.rules[0].injections, 4);
    // New clients can send a request before their first native write.
    // Exercise the shared Claude Code / OpenCode refresh path with the
    // fixture gateway. No explicit refresh or follow-up prompt is allowed.
    const late = openSessionDatabase();
    try {
      const writeFirstTurn = async () => {
        // The first three index attempts can all precede the client's write.
        await delay(215);
        late.exec("BEGIN");
        late
          .prepare(
            "INSERT INTO session VALUES('ses_late','First turn',?,'1.18.15',?,?)",
          )
          .run(project, instant + 50, instant + 50);
        late
          .prepare("INSERT INTO message VALUES('msg_late','ses_late',?,?,?)")
          .run(instant + 50, instant + 50, JSON.stringify({ role: "user" }));
        late
          .prepare(
            "INSERT INTO part VALUES('prt_late','msg_late','ses_late',?,?,?)",
          )
          .run(
            instant + 50,
            instant + 50,
            JSON.stringify({ type: "text", text: "继续导出账单" }),
          );
        late.exec("COMMIT");
      };
      const [reply] = await Promise.all([
        query("ses_late", "继续导出账单"),
        writeFirstTurn(),
      ]);
      assert.match(reply, /Worksha 历史参考.*请导出账单/s);
      assert.doesNotMatch(
        await query("ses_missing", "继续导出账单"),
        /Worksha 历史参考/,
      );
      assert.equal((await get()).data.rules[0].injections, 5);
      const added = (
        await memory({ action: "sources", query: "", projectId })
      ).data.items.find((s) => s.agent === "opencode" && s.id !== op.id);
      assert(added);
      await markHelpful(added.id);
      await memory(
        { action: "makeTemporary", sessionId: added.id },
        view.scope,
      );
      assert.equal(savedVotes(task.id), 0);
      assert.deepEqual(await history(), []);
    } finally {
      late.exec("DELETE FROM part WHERE id='prt_late'");
      late.exec("DELETE FROM message WHERE id='msg_late'");
      late.exec("DELETE FROM session WHERE id='ses_late'");
      late.close();
    }
    renameSync(duplicate, path.join(root, "duplicate.db"));
    await sources();
    await markHelpful(op.id);
    const check = () =>
      memory({ action: "check", projectId, expected: rule.id }, view.scope);
    await check();
    await delay(400);
    assert.equal(
      prompts.length,
      1,
      "unchanged evidence should not repeat billing",
    );
    const addMessage = openSessionDatabase();
    addMessage
      .prepare("INSERT INTO message VALUES('msg_two','ses_one',?,?,?)")
      .run(instant + 55, instant + 55, JSON.stringify({ role: "assistant" }));
    addMessage
      .prepare("INSERT INTO part VALUES('prt_two','msg_two','ses_one',?,?,?)")
      .run(
        instant + 55,
        instant + 55,
        JSON.stringify({ type: "text", text: "最新对话回执" }),
      );
    addMessage
      .prepare("UPDATE session SET time_updated=? WHERE id='ses_one'")
      .run(instant + 55);
    addMessage.close();
    broken = true;
    await sources();
    for (let n = 0; n < 30 && prompts.length === 1; n++) {
      await check();
      await delay(150);
    }
    assert.equal(prompts.length, 2);
    assert.match(prompts[1], /最新对话回执/);
    const failed = await wait(/无效/);
    assert.equal((await list())[0].id, task.id);
    broken = false;
    hold = true;
    await configure(failed.id);
    const pending = await wait(/正在整理/);
    for (let n = 0; n < 40 && !release; n++) await delay(50);
    assert(release);
    await memory(
      { action: "pause", projectId, expected: pending.id },
      view.scope,
    );
    release();
    await delay(180);
    assert.equal(
      (await list())[0].id,
      task.id,
      "late replies after pause must be ignored",
    );
    assert.doesNotMatch(
      await query("ses_one", "请继续导出账单"),
      /Worksha 历史参考/,
    );
    release = undefined;
    config.confirmedOnly = true;
    await configure((await get()).data.rules[0].id);
    const editing = await wait(/正在整理/);
    for (let n = 0; n < 40 && !release; n++) await delay(50);
    assert(release);
    assert.doesNotMatch(
      await query("ses_one", "继续导出账单"),
      /Worksha 历史参考/,
      "pending review",
    );
    const detail = (
      await memory(
        { action: "read", id: task.id, revision: task.revision },
        view.scope,
      )
    ).data;
    const confirmed = await memory(
      {
        action: "save",
        id: task.id,
        revision: task.revision,
        title: "手动核对的任务",
        sessionIds: detail.sources.map((s) => s.id),
        entries: detail.task.entries.map(({ key, kind, text }) => ({
          key,
          kind,
          text,
        })),
      },
      view.scope,
    );
    release();
    await delay(200);
    const reviewed = await list();
    assert.equal(savedVotes(task.id), 0);
    assert.equal(reviewed.length, 1);
    assert.equal(reviewed[0].title, "手动核对的任务");
    assert.equal(
      (await context()).usage,
      null,
      "prior version must not be displayed as current",
    );
    assert(!reviewed[0].automatic);
    assert.match(await query("ses_one", "继续导出账单"), /Worksha 历史参考/);
    const withdrawn = await memory(
      { action: "withdraw", ...confirmed },
      view.scope,
    );
    assert.equal(withdrawn.revision, confirmed.revision + 1);
    assert.equal((await list())[0].review, "withdrawn");
    assert.equal((await context()).usage, null);
    await memory({ action: "withdraw", ...confirmed }, view.scope, 409);
    await memory({ action: "withdraw", ...withdrawn }, view.scope, 409);
    assert.doesNotMatch(
      await query("ses_one", "继续导出账单"),
      /Worksha 历史参考/,
    );
    const restored = await memory(
      {
        action: "save",
        ...withdrawn,
        title: "手动核对的任务",
        sessionIds: detail.sources.map((s) => s.id),
        entries: detail.task.entries.map(({ key, kind, text }) => ({
          key,
          kind,
          text,
        })),
      },
      view.scope,
    );
    assert.equal(restored.revision, withdrawn.revision + 1);
    assert.match(await query("ses_one", "继续导出账单"), /Worksha 历史参考/);
    await markHelpful(op.id);
    release = undefined;
    await configure(editing.id);
    const running = await wait(/正在整理/);
    for (let n = 0; n < 40 && !release; n++) await delay(50);
    assert(release);
    await memory({ action: "forget", ...restored }, view.scope);
    assert.equal(savedVotes(restored.id), 0);
    assert.doesNotMatch(
      prompts.at(-1),
      /请导出账单|改为 JSON/,
      "manually confirmed evidence must not be resent",
    );
    release();
    hold = false;
    await delay(220);
    assert.equal(
      (await list()).length,
      0,
      "forgotten task must not be recreated",
    );
    assert.equal(
      (await context()).usage,
      null,
      "forgotten evidence is no longer available",
    );

    assert.doesNotMatch(
      await query("ses_one", "记住：白杨归档使用 JSON 格式"),
      /Worksha 项目记忆处理结果/,
    );
    Object.assign(config, {
      futureOnly: true,
      autoDecisions: true,
      chatCommands: true,
      resumeTasks: dynamic,
    });
    await configure(running.id);
    const smart = await wait(/没有待整理/);
    assert.match(
      await query("ses_one", "记住：白杨归档使用 JSON 格式"),
      /没能核对当前会话/,
    );
    assert.equal((await list()).length, 0);
    const decide = async (format, index) => {
      for (const sessionId of ["archive-copy-" + index, "archive-" + index]) {
        writeFileSync(
          path.join(claude, sessionId + ".jsonl"),
          JSON.stringify({
            type: "user",
            sessionId,
            uuid: randomUUID(),
            cwd: project,
            timestamp: new Date().toISOString(),
            message: {
              id: randomUUID(),
              role: "user",
              content:
                "最终决定，北辰图纸归档统一采用 " +
                format +
                (format === "SVG"
                  ? " 格式，批次代号为 PRESERVE-4。"
                  : " 格式。"),
            },
          }) + "\n",
        );
      }
      await sources(5 + 2 * index);
      await memory(
        { action: "check", projectId, expected: smart.id },
        view.scope,
      );
      await wait(index === 1 ? /本次自动记住 1 项/ : /待核对 1 项/);
    };
    await decide("SVG", 1);
    assert.equal(
      JSON.parse(prompts.at(-1).split("\n").at(-1)).filter((r) =>
        r.text.includes("PRESERVE-4"),
      ).length,
      1,
    );
    const originalChoice = (await list())[0];
    assert.equal(originalChoice.review, "applied");
    const archiveQuery = () => query("ses_one", "北辰图纸归档采用什么格式？");
    assert.match(await archiveQuery(), /Worksha 历史参考.*SVG/s);
    assert.doesNotMatch(
      await query("ses_one", "我决定，北辰图纸归档统一采用 PDF 格式。"),
      /Worksha 历史参考/,
    );
    await decide("PDF", 2);
    assert.doesNotMatch(prompts.at(-1), /SVG/);
    const change = (await list()).find((t) => t.review === "conflict");
    assert(change);
    assert.equal(originalChoice.group, "agreement");
    assert.equal(change.group, "review");
    const overview = (
      await memory(
        {
          action: "highlights",
          versions: [originalChoice, change].map(({ id, revision }) => ({
            id,
            revision,
          })),
        },
        view.scope,
      )
    ).data.items;
    assert.match(overview[0].excerpt.text, /SVG/);
    assert.match(overview[1].previous.text, /SVG/);
    assert.match(overview[1].excerpt.text, /PDF/);
    const comparison = (
      await memory(
        { action: "read", id: change.id, revision: change.revision },
        view.scope,
      )
    ).data;
    assert.equal(comparison.previous.id, originalChoice.id);
    const conflictActivity = await activity(comparison.sources[0].id);
    const held = conflictActivity.changes.find((t) => t.id === change.id);
    assert.equal(held.review, "conflict");
    assert.match(held.previous, /SVG/);
    assert.match(held.text, /PDF/);
    assert.equal(held.canWithdraw, false);
    assert.equal(
      (await activity()).changes.some((t) => t.id === change.id),
      false,
    );
    assert.equal(comparison.task.title, "北辰图纸归档");
    assert.match(await archiveQuery(), /SVG/);
    const accept = {
      action: "save",
      id: change.id,
      revision: change.revision,
      title: change.title,
      sessionIds: comparison.sources.map((s) => s.id),
      entries: comparison.task.entries.map(({ key, kind, text }) => ({
        key,
        kind,
        text,
      })),
    };
    await memory(accept, view.scope, 409);
    await memory(
      { ...accept, replaces: { id: originalChoice.id, revision: 0 } },
      view.scope,
      409,
    );
    assert.deepEqual(comparison.previous.retain, ["批次代号为 PRESERVE-4"]);
    const merge = { action: "merge", id: change.id, revision: change.revision };
    await memory(
      { ...merge, replaces: { id: originalChoice.id, revision: 0 } },
      view.scope,
      409,
    );
    const chosen = {
      ...(dynamic ? merge : accept),
      replaces: { id: originalChoice.id, revision: originalChoice.revision },
    };
    const updated = await memory(chosen, view.scope);
    await memory(chosen, view.scope, 409);
    const after = (
      await memory(
        { action: "read", id: updated.id, revision: updated.revision },
        view.scope,
      )
    ).data;
    assert.equal(after.sources.length, dynamic ? 2 : 1);
    const accepted = (await activity(comparison.sources[0].id)).changes.find(
      (t) => t.id === updated.id,
    );
    assert.equal(accepted.canWithdraw, false);
    assert.equal(accepted.previous, null);
    assert.equal(accepted.revision, updated.revision);
    assert.equal(after.handoff.includes("PRESERVE-4"), dynamic);
    const answer = await archiveQuery();
    assert.equal(answer.includes("PRESERVE-4"), dynamic);
    assert.match(answer, /PDF/);
    assert.doesNotMatch(answer, /SVG/);
    const records = await list();
    assert.equal(
      records.find((t) => t.id === originalChoice.id).review,
      "withdrawn",
    );
    assert.equal(
      records.find((t) => t.id === originalChoice.id).historyReason,
      "superseded",
    );
    for (const { id, revision } of records)
      await memory({ action: "forget", id, revision }, view.scope);
    const beforeRepeat = prompts.length;
    await memory(
      { action: "check", projectId, expected: smart.id },
      view.scope,
    );
    await wait(/没有待整理|本次自动记住 1 项/);
    assert.equal(
      prompts.length,
      beforeRepeat,
      "a forgotten decision should not return via a same-batch duplicate",
    );
    // A matching session id alone cannot authorize writes. The exact latest
    // user turn, not a tool, assistant, retry, or old transcript is required.
    const database = openSessionDatabase();
    const originalTime = database
      .prepare("SELECT time_updated FROM session WHERE id='ses_one'")
      .get().time_updated;
    let seq = 0;
    let lastUser;
    const appendTurn = async (
      text,
      role = "user",
      prior = lastUser,
      deliver = true,
    ) => {
      const at = Date.now(),
        id = "msg_command_" + ++seq;
      database
        .prepare("INSERT INTO message VALUES(?,?,?,?,?)")
        .run(id, "ses_one", at, at, JSON.stringify({ role }));
      database
        .prepare("INSERT INTO part VALUES(?,?,?,?,?,?)")
        .run(
          "prt_" + id,
          id,
          "ses_one",
          at,
          at,
          JSON.stringify({ type: "text", text }),
        );
      database
        .prepare("UPDATE session SET time_updated=? WHERE id='ses_one'")
        .run(at);
      await sources(9);
      if (role === "user") lastUser = text;
      if (!deliver) return;
      return query("ses_one", text, prior);
    };
    const direct = "记住：白杨归档使用 JSON 格式，交接代号为 FIR-777";
    const forget = "忘掉刚才的决定";
    try {
      assert.match(await appendTurn(direct, "assistant"), /没有改动记忆/);
      assert.equal((await list()).length, 0);
      assert.match(await appendTurn(direct), /已记住这条项目约定/);
      const card = (await list())[0];
      assert.equal(card.title, "白杨归档");
      assert.equal(card.review, "applied");
      const record = await activity();
      assert.equal(record.changes[0].id, card.id);
      assert.equal(record.changes[0].canWithdraw, true);
      assert.match(record.changes[0].text, /FIR-777/);
      assert.deepEqual(record.command, (await get()).data.rules[0].lastCommand);
      assert.equal((await activity(comparison.sources[0].id)).command, null);
      assert.match((await get()).data.rules[0].lastCommand.status, /已记住/);
      await query("ses_one", direct);
      assert.equal((await list()).length, 1);
      assert.match(await query("ses_one", forget), /没有改动记忆/);
      assert.equal((await list()).length, 1);
      assert.match(await appendTurn(forget), /已忘记这条自动决定/);
      assert.match((await activity()).command.status, /已忘记/);
      assert(!JSON.stringify(await activity()).includes("FIR-777"));
      assert.equal((await list()).length, 0);
      await query("ses_one", direct);
      assert.equal((await list()).length, 0);
      assert.match(await appendTurn("记住：如果改为 PDF 呢？"), /没有改动记忆/);
      assert.equal((await list()).length, 0);
      assert.match(await appendTurn("记住这个"), /没有改动记忆/);
      assert.equal((await list()).length, 0);
      // The CLI can quote the entire prior message. Cross-check both copies,
      // without turning a different user turn on the wire into authority.
      const fact = JSON.stringify("发票导出采用 CSV 格式。");
      await appendTurn(fact);
      assert.match(
        await appendTurn("记住这个", "user", "发票导出采用 JSON 格式。"),
        /没有改动记忆/,
      );
      assert.equal((await list()).length, 0);
      await appendTurn(fact);
      assert.match(await appendTurn("以后都用这个方案"), /已记住这条/);
      assert.equal((await list())[0].title, "发票导出");
      assert.match(await appendTurn("忘记：发票导出"), /已忘记这条/);
      await appendTurn("记住：日程归档使用 UTC 时区");
      const remembered = (await activity()).changes[0];
      assert(remembered.canWithdraw);
      const undo = {
        action: "withdraw",
        id: remembered.id,
        revision: remembered.revision,
      };
      const undone = await memory(undo, view.scope);
      await memory(undo, view.scope, 409);
      const updatedActivity = await activity();
      assert.equal(updatedActivity.changes[0].review, "withdrawn");
      assert.equal(updatedActivity.changes[0].canWithdraw, false);
      assert.doesNotMatch(updatedActivity.command.status, /已记住/);
      await memory({ action: "forget", ...undone }, view.scope);
      assert.equal((await list()).length, 0);
      assert.match(
        await appendTurn("记住：春江账单使用CSV格式，有效期截至2001/3/9"),
        /已过期/,
      );
      assert.equal((await list()).length, 0);
      assert.match(
        await appendTurn("记住：晨星周报，我偏好使用横向模板"),
        /已记住这条偏好/,
      );
      const preferenceCard = (await list())[0];
      assert.equal(preferenceCard.category, "preference");
      assert.equal(preferenceCard.group, "agreement");
      await memory(
        {
          action: "forget",
          id: preferenceCard.id,
          revision: preferenceCard.revision,
        },
        view.scope,
      );
      assert.match(
        await appendTurn("记住：晨星周报仅当前对话使用横向模板"),
        /临时要求/,
      );
      assert.equal((await list()).length, 0);
      const convention = "晚霞运输统一采用仓库编号 BC-203";
      assert.match(
        await appendTurn("记住：" + convention),
        /已记住这条项目约定/,
      );
      assert.match(
        await appendTurn("记住：晚霞运输使用仓库编号 BC-203"),
        /已合并/,
      );
      assert.equal((await list()).length, 1);
      await appendTurn("记住：晚霞运输统一采用仓库编号 BC-204 已作废");
      assert.equal((await list())[0].review, "applied");
      assert.match(
        await appendTurn("记住：" + convention + " 已作废"),
        /标为失效/,
      );
      const retired = await list();
      assert.equal(retired.length, 1);
      assert.equal(retired[0].group, "history");
      assert.equal(retired[0].historyReason, "obsolete");
      await memory(
        { action: "forget", id: retired[0].id, revision: retired[0].revision },
        view.scope,
      );
      console.log(
        "PASS preference, temporary, exact duplicate and scoped retirement",
      );
      await appendTurn("记住：春江账单统一采用 CSV 格式");
      const first = (await list())[0];
      assert.match(await appendTurn("记住：春江账单使用CSV格式"), /已合并/);
      assert.deepEqual(
        (await list()).map((t) => t.id),
        [first.id],
      );
      assert.match(await appendTurn("记住：春江账单采用TSV格式"), /等你核对/);
      const variants = await list();
      assert.equal(variants.length, 2);
      assert.equal(variants.find((t) => t.id !== first.id).review, "conflict");
      assert.equal(variants.find((t) => t.id === first.id).revision, 1);
      for (const { id, revision } of variants)
        await memory({ action: "forget", id, revision }, view.scope);
      // Actual OpenCode run can wrap an argument containing spaces in quotes
      // on both the native text part and the outgoing request.
      const quoted = JSON.stringify(
        "记住：松林返修登记统一采用批次代号 HS-48E954",
      );
      assert.match(await appendTurn(quoted), /已记住这条项目约定/);
      const wrapped = (await activity()).changes[0];
      assert.equal(wrapped.title, "松林返修登记");
      assert.equal(wrapped.savedVia, "command");
      assert.equal(wrapped.text, "松林返修登记统一采用批次代号 HS-48E954");
      await appendTurn(JSON.stringify("忘记：松林返修登记"));
      assert.equal((await list()).length, 1);
      assert.equal((await activity()).command.retry, undefined);
      await memory(
        { action: "forget", id: wrapped.id, revision: wrapped.revision },
        view.scope,
      );

      // Recovery uses a verified native turn, not text supplied by the UI.
      const missed = async (text) => {
        await appendTurn(text, "user", undefined, false);
        const command = (await activity()).command;
        assert.equal(command.failed, true);
        assert(command.retry?.eventId);
        assert.deepEqual((await context()).command, command);
        return {
          action: "retryRemember",
          sessionId: op.id,
          token: command.retry.token,
        };
      };
      const earlier = await missed("记住：白鹭巡检统一采用 PDF 格式");
      const next = await missed(
        JSON.stringify("记住：青峰图纸导出统一采用 SVG 格式"),
      );
      assert.match(
        await query("ses_one", "记住：伪造的另一个指令使用 JSON"),
        /没有改动记忆/,
      );
      assert.equal(
        (await activity()).command.retry.text,
        "青峰图纸导出统一采用 SVG 格式",
      );
      await memory(next, undefined, 409);
      assert.deepEqual(
        (await activity()).pending.map((p) => p.token),
        [next.token, earlier.token],
      );
      await appendTurn("聊点别的，明天的日程如何？", "user", undefined, false);
      await appendTurn(
        "记住：这是助手说的，不是用户指令",
        "assistant",
        undefined,
        false,
      );
      assert.deepEqual(
        (await context()).pending.map((p) => p.token),
        [next.token, earlier.token],
      );
      await memory(
        { ...next, sessionId: comparison.sources[0].id },
        view.scope,
        409,
      );
      assert.equal((await list()).length, 0);
      assert.match((await memory(next, view.scope)).status, /已补存/);
      await memory(next, view.scope, 409);
      const repaired = await activity();
      assert.equal(repaired.command.failed, false);
      assert.equal(repaired.changes[0].savedVia, "retry");
      assert.equal(
        (await list()).find((t) => t.id === repaired.changes[0].id).savedVia,
        "retry",
      );
      assert.equal(repaired.command.retry, undefined);
      assert.deepEqual(
        repaired.pending.map((p) => p.token),
        [earlier.token],
      );
      assert.match(repaired.changes[0].text, /SVG/);
      assert.equal((await list()).length, 1);
      const repairedRef = repaired.changes[0];
      await memory(
        {
          action: "forget",
          id: repairedRef.id,
          revision: repairedRef.revision,
        },
        view.scope,
      );
      await memory(next, view.scope, 409);
      assert.equal((await activity()).command.retry, undefined);
      assert.equal((await list()).length, 0);
      // The same decision can occur twice before either instance is saved.
      const repeated = await missed("记住：白鹭巡检统一采用 PDF 格式");
      assert.equal((await activity()).pending.length, 1);
      const simultaneous = await Promise.allSettled([
        memory(earlier, view.scope),
        memory(repeated, view.scope),
      ]);
      assert.equal(
        simultaneous.filter((r) => r.status === "fulfilled").length,
        1,
      );
      assert.equal((await list()).length, 1);
      await memory(earlier, view.scope, 409);
      await memory(repeated, view.scope, 409);
      const closed = (await list())[0];
      await memory(
        { action: "forget", id: closed.id, revision: closed.revision },
        view.scope,
      );
      assert.deepEqual((await activity()).pending, []);
      await memory(earlier, view.scope, 409);
      await memory(repeated, view.scope, 409);
      assert.equal((await list()).length, 0);
      // Read beyond the 40-item model preview without widening the model input.
      const older = await missed("记住：旧页印刷采用 PNG 格式");
      for (let i = 0; i < 43; i++)
        await appendTurn("继续第" + i + "轮", "user", undefined, false);
      const beforeEdit = await activity();
      assert.deepEqual(
        beforeEdit.pending.map((p) => p.token),
        [older.token],
      );
      const id = "prt_msg_command_" + (seq - 43);
      database
        .prepare("UPDATE part SET data=? WHERE id=?")
        .run(JSON.stringify({ type: "text", text: "修改后的普通文字" }), id);
      database
        .prepare("UPDATE session SET time_updated=? WHERE id='ses_one'")
        .run(Date.now());
      await sources(9);
      await memory(older, view.scope, 409);
      assert.deepEqual((await activity()).pending, []);
      assert.equal((await list()).length, 0);
      // Roll back just the memory write in the isolated sidecar. Reading a
      // different, missed turn must never give it automatic write authority.
      const local = new DatabaseSync(path.join(data, "local-agent.sqlite3"), {
        timeout: 5000,
      });
      const block = () =>
        local.exec(
          "CREATE TRIGGER block_memory BEFORE INSERT ON task_memory_v1 BEGIN SELECT RAISE(ABORT, 'fixture rollback'); END",
        );
      const resume = () => local.exec("DROP TRIGGER IF EXISTS block_memory");
      const until = async (check) => {
        for (let attempt = 0; attempt < 100; attempt++) {
          if (await check()) return;
          await delay(150);
        }
        assert.fail("local recovery did not finish");
      };
      try {
        const manual = await missed("记住：江心决算采用 XLS 格式");
        const incoming = JSON.stringify("记住：红岭结转采用 CSV 格式");
        block();
        assert.match(await appendTurn(incoming), /自动重试/);
        const recent = (await activity()).pending;
        assert.deepEqual(
          recent.map((i) => i.retrying),
          [true, false],
        );
        const before = calls.length;
        // The first retry fails as well. No extra provider request is needed.
        await delay(2600);
        assert.equal((await list()).length, 0);
        resume();
        await until(async () => (await list()).length === 1);
        const saved = await activity();
        assert.match(saved.command.status, /已自动补存/);
        assert.equal(saved.changes[0].eventId, recent[0].eventId);
        assert.equal(saved.changes[0].savedVia, "retry");
        assert.deepEqual(
          saved.pending.map((i) => i.token),
          [manual.token],
        );
        assert.equal(calls.length, before);
        await memory({ ...manual, token: recent[0].token }, view.scope, 409);
        const erase = async () => {
          for (const { id, revision } of await list())
            await memory({ action: "forget", id, revision }, view.scope);
        };
        await erase();
        // Two occurrences were queued before a manual save and forget.
        // Retirement covers the entire millisecond of the forget operation.
        // A genuinely new instruction must start after that cutoff.
        const forgottenAt = Date.now();
        await until(() => Date.now() > forgottenAt);
        block();
        assert.match(await appendTurn(incoming), /自动重试/);
        assert.match(await appendTurn(incoming), /自动重试/);
        const [duplicate] = (await activity()).pending;
        resume();
        await memory({ ...manual, token: duplicate.token }, view.scope);
        await erase();
        await delay(2800);
        await query("ses_one", incoming, incoming);
        assert.equal((await list()).length, 0);
        assert.deepEqual(
          (await activity()).pending.map((i) => i.token),
          [manual.token],
        );
        await memory(manual, view.scope);
        await erase();
        // The pending marker itself can be the write that failed.
        local.exec(
          "CREATE TRIGGER block_marker BEFORE INSERT ON task_memory_pending BEGIN SELECT RAISE(ABORT, 'fixture rollback'); END",
        );
        assert.match(
          await appendTurn("记住：九峰复核采用 PNG 格式"),
          /自动重试/,
        );
        local.exec("DROP TRIGGER block_marker");
        await until(async () => (await list()).length === 1);
        assert.match((await activity()).command.status, /已自动补存/);
        await erase();
        block();
        assert.match(
          await appendTurn("记住：后街日报采用 TXT 格式"),
          /自动重试/,
        );
        const changed = (await activity()).pending[0];
        database
          .prepare("UPDATE part SET data=? WHERE id=?")
          .run(
            JSON.stringify({ type: "text", text: "这只是草稿" }),
            "prt_msg_command_" + seq,
          );
        database
          .prepare("UPDATE session SET time_updated=? WHERE id='ses_one'")
          .run(Date.now());
        await sources(9);
        resume();
        await delay(2700);
        assert.equal((await list()).length, 0);
        await memory({ ...manual, token: changed.token }, view.scope, 409);
        assert.deepEqual((await activity()).pending, []);
        console.log(
          "PASS local retry after rollback and marker failure, no model replay, manual-only history, forgotten duplicates fenced",
        );
      } finally {
        resume();
        local.exec("DROP TRIGGER IF EXISTS block_marker");
        local.close();
      }
      console.log(
        "PASS verified OpenCode quoted saves and session-bound recovery, stale, replay and forgotten commands rejected",
      );
    } finally {
      // Later paging tests read this same session and expect the original fixture.
      database.exec("BEGIN IMMEDIATE");
      for (let i = 1; i <= seq; i++) {
        const id = "msg_command_" + i;
        database.prepare("DELETE FROM part WHERE id=?").run("prt_" + id);
        database.prepare("DELETE FROM message WHERE id=?").run(id);
      }
      database
        .prepare("UPDATE session SET time_updated=? WHERE id='ses_one'")
        .run(originalTime);
      database.exec("COMMIT");
      database.close();
      await sources(9);
    }
    const lifecycle = "report-lifecycle";
    writeFileSync(
      path.join(claude, lifecycle + ".jsonl"),
      [
        ["user", "最终决定，海棠报表归档统一采用 CSV 格式。"],
        ["user", "这次临时用 JSON 格式，仅此一次。"],
        ["assistant", "好的，已切换到 EXCEPTION-ONLY。"],
        ["user", "给财务的副本改为 XLSX，仅此一次。"],
        ["assistant", "好的，已处理 FINANCE-ONLY。"],
        ["user", "下一步补海棠报表归档的跨日测试。"],
      ]
        .map(([role, content], n) =>
          JSON.stringify({
            type: role,
            sessionId: lifecycle,
            uuid: randomUUID(),
            cwd: project,
            timestamp: new Date(Date.now() + n).toISOString(),
            message: { id: randomUUID(), role, content },
          }),
        )
        .join("\n") + "\n",
    );
    await sources(10);
    await memory(
      { action: "check", projectId, expected: smart.id },
      view.scope,
    );
    await wait(/本次自动记住 1 项，待核对 0 项，任务进展 1 项/);
    const material = JSON.parse(prompts.at(-1).split("\n").at(-1));
    assert.doesNotMatch(
      JSON.stringify(material),
      /EXCEPTION-ONLY|临时用 JSON|财务的副本|FINANCE-ONLY/,
    );
    const savedItems = await list();
    assert.equal(savedItems.length, 2);
    const decision = savedItems.find((t) => t.group === "agreement");
    const progress = savedItems.find((t) => t.group === "progress");
    assert.equal(decision.review, "applied");
    assert.equal(progress.review, null);
    const step = (
      await memory(
        { action: "read", id: progress.id, revision: progress.revision },
        view.scope,
      )
    ).data;
    assert.equal(step.previous, null);
    assert.equal(step.task.entries[0].kind, "followUp");
    assert.match(step.task.entries[0].text, /下一步补海棠报表归档的跨日测试/);
    const handoff = {
      action: "projectMemory",
      projectId,
      task: { id: progress.id, revision: progress.revision },
      guides: false,
    };
    const packet = (await memory(handoff, view.scope)).data;
    assert.deepEqual(packet.guides, []);
    assert.equal(packet.progress.title, progress.title);
    assert.deepEqual(packet.progress.entries, step.task.entries);
    assert(
      packet.knowledge.some(
        (k) => k.id === decision.id && k.text.includes("CSV"),
      ),
    );
    assert.doesNotMatch(
      JSON.stringify(packet.progress),
      /EXCEPTION-ONLY|FINANCE-ONLY/,
    );
    await memory({ ...handoff, projectId: "other" }, view.scope, 409);
    await memory(
      { ...handoff, task: { id: decision.id, revision: decision.revision } },
      view.scope,
      409,
    );
    const recallReport = () => query("ses_one", "海棠报表归档采用什么格式？");
    assert.match(await recallReport(), /Worksha 历史参考.*CSV/s);
    for (const input of [
      "海棠报表归档这次临时用 JSON",
      "海棠报表归档先试试 JSON",
      "For this run, use JSON for 海棠报表归档",
    ])
      assert.doesNotMatch(await query("ses_one", input), /Worksha 历史参考/);
    const resume = () => query("ses_one", "继续海棠报表归档，下一步是什么？");
    const firstResume = await resume();
    if (dynamic) {
      assert.match(firstResume, /跨日测试/);
      assert.match(firstResume, /related.*CSV/s);
      assert.doesNotMatch(firstResume, /EXCEPTION-ONLY|FINANCE-ONLY/);
      assert.equal((await activity()).usage.id, progress.id);
      assert.equal((await activity()).earlier[0].id, decision.id);
    } else {
      assert.doesNotMatch(firstResume, /跨日测试/);
    }
    const confirmedProgress = await memory(
      {
        action: "save",
        id: progress.id,
        revision: progress.revision,
        title: progress.title,
        sessionIds: step.sources.map((s) => s.id),
        entries: step.task.entries.map(({ key, kind, text }) => ({
          key,
          kind,
          text,
        })),
      },
      view.scope,
    );
    assert.doesNotMatch(await recallReport(), /跨日测试/);
    assert.match(await resume(), /Worksha 历史参考.*跨日测试/s);
    const unknownId = "继续「海棠报表归档补录」这项任务，给出验收编号。";
    const missing = await query("ses_one", unknownId);
    assert.doesNotMatch(missing, /Worksha 历史参考|跨日测试|FINANCE-ONLY/);
    if (dynamic) {
      assert.match(missing, /Worksha 回答边界.*无法从现有记录确认编号/s);
      assert.match(
        await query("ses_one", "继续海棠报表归档，给出验收编号和进度。"),
        /Worksha 回答边界.*跨日测试/s,
      );
    } else {
      assert.doesNotMatch(missing, /Worksha 回答边界/);
    }
    for (const input of [
      "临时会话：" + unknownId,
      "继续「海棠报表归档补录」这项任务，生成一个新的验收编号。",
    ]) {
      assert.doesNotMatch(await query("ses_one", input), /Worksha 回答边界/);
    }
    for (const prompt of [
      "继续「海棠报表归档补录」这项任务，下一步是什么？",
      "继续上次财务报表的归档，给出归档编号和进度。",
      "任务「海棠报表归档补录」已经准备好，下一步补跨日测试。",
    ]) {
      assert.doesNotMatch(await query("ses_one", prompt), /Worksha 历史参考/);
    }
    assert.equal((await activity()).usage.id, confirmedProgress.id);
    assert.equal((await activity()).usage.reason, "resume");
    assert.match((await activity()).usage.text, /跨日测试/);
    await memory(handoff, view.scope, 409);
    const audit = (
      await memory(
        { action: "projectMemory", projectId, guides: false },
        view.scope,
      )
    ).data;
    assert(
      audit.receipts.some(
        (r) =>
          r.id === confirmedProgress.id &&
          r.reason === "resume" &&
          r.source.agent === "opencode",
      ),
    );
    assert(
      !audit.receipts.some(
        (r) => r.id === progress.id && r.revision === progress.revision,
      ),
    );
    assert(!JSON.stringify(audit).includes(home));
    assert.match(await recallReport(), /Worksha 历史参考.*CSV/s);
    const seen = await activity();
    assert.equal(seen.usage.id, decision.id);
    assert.match(
      seen.usage.reason,
      /^(namedField|topicAndAction|keywords|semantic|reranked)$/,
    );
    assert.deepEqual(
      seen.earlier.map((item) => item.id),
      [confirmedProgress.id],
    );
    assert.equal(seen.earlier[0].reason, "resume");
    assert.equal(
      seen.usage.references.map((ref) => ref.text).join(" "),
      seen.usage.text,
    );
    const origin = seen.usage.references[0];
    assert.equal(origin.agent, "claude");
    const once = {
      action: "markUnrelated",
      sessionId: op.id,
      id: decision.id,
      revision: decision.revision,
      at: seen.usage.at,
      unrelated: true,
    };
    await memory(once, undefined, 409);
    await memory({ ...once, at: "stale" }, view.scope, 409);
    await memory(once, view.scope);
    assert.equal((await activity()).usage.unrelated, true);
    assert.equal(savedVotes(decision.id), 0);
    await memory(once, view.scope, 409);
    await memory({ ...once, unrelated: false }, view.scope);
    assert.equal((await activity()).usage.unrelated, false);
    await memory(once, view.scope);
    assert.match(await recallReport(), /Worksha 历史参考.*CSV/s);
    const nextHit = (await activity()).usage;
    assert.equal(nextHit.unrelated, false);
    assert.equal(nextHit.feedback, "neutral");
    await memory({ ...once, unrelated: false }, view.scope, 409);
    const pause = {
      action: "setAutomaticUse",
      id: decision.id,
      revision: decision.revision,
      stamp: null,
      paused: true,
    };
    await memory(pause, undefined, 409);
    await memory(
      { ...pause, revision: decision.revision + 1 },
      view.scope,
      409,
    );
    const paused = await memory(pause, view.scope);
    assert(paused.paused && paused.stamp);
    assert.deepEqual((await activity()).usage.autoUse, paused);
    assert.deepEqual(
      (await list()).find((t) => t.id === decision.id).autoUse,
      paused,
    );
    await memory(pause, view.scope, 409);
    await memory({ ...pause, paused: false }, view.scope, 409);
    assert.doesNotMatch(await recallReport(), /Worksha 历史参考/);
    const original = (
      await memory(
        { action: "read", id: decision.id, revision: decision.revision },
        view.scope,
      )
    ).data;
    const edit = {
      action: "save",
      id: decision.id,
      revision: decision.revision,
      title: original.task.title,
      sessionIds: original.sources.map((s) => s.id),
      entries: original.task.entries.map(({ key, kind, text }) => ({
        key,
        kind,
        text: text.replace("CSV", "XLSX"),
      })),
    };
    const corrected = await memory(edit, view.scope);
    await memory(edit, view.scope, 409);
    const afterEdit = await activity();
    assert.equal(
      afterEdit.usage,
      null,
      "never relabel an old receipt with the corrected text",
    );
    assert.equal(afterEdit.earlier[0].id, confirmedProgress.id);
    const changed = (await activity(origin.sessionId)).changes.find(
      (t) => t.id === corrected.id,
    );
    assert.equal(changed.entries[0].corrected, true);
    assert.equal(changed.entries[0].eventId, origin.eventId);
    assert.equal(changed.autoUse.paused, true);
    const suspendedWire = await resume();
    assert.match(suspendedWire, /Worksha 历史参考.*跨日测试/s);
    assert.doesNotMatch(suspendedWire, /CSV|XLSX/);
    assert.doesNotMatch(await recallReport(), /Worksha 历史参考/);
    const allow = { ...pause, paused: false, stamp: paused.stamp };
    await memory(allow, view.scope, 409);
    const active = await memory(
      { ...allow, revision: corrected.revision },
      view.scope,
    );
    assert.equal(active.paused, false);
    assert.notEqual(active.stamp, paused.stamp);
    await memory({ ...pause, revision: corrected.revision }, view.scope, 409);
    if (dynamic) {
      const updated = await resume();
      assert.match(updated, /related.*XLSX/s);
      assert.doesNotMatch(updated, /CSV/);
    }
    const afterWire = await recallReport();
    assert.match(afterWire, /Worksha 历史参考.*XLSX/s);
    assert.doesNotMatch(afterWire, /CSV|跨日测试/);
    const revised = (await activity()).usage;
    assert.equal(revised.revision, corrected.revision);
    assert.equal(revised.references[0].corrected, true);
    assert.equal(revised.references[0].eventId, origin.eventId);
    console.log(
      "PASS memory controls • one-off feedback, fresh hit, project pause, stale actions, correction while paused and re-enable",
    );
    await memory({ action: "withdraw", ...corrected }, view.scope);
    assert.equal((await activity()).usage, null);
    assert.doesNotMatch(await recallReport(), /Worksha 历史参考/);
    console.log(
      "PASS conversation memory • verified reasons, earlier references, corrected wire content, stale version rejection and withdrawal",
    );
    for (const { id, revision } of await list())
      await memory({ action: "forget", id, revision }, view.scope);
    console.log(
      "PASS project memory • durable agreement, temporary override, resumption and receipt isolation",
    );
    // Both flows still own the current route here. The next cases deliberately
    // invalidate its credentials or service version.
    await checkAnswer(query, (await get()).data.services[0].id, 10);
    const primaryRule = (snapshot) =>
      snapshot.data.rules.find((r) => r.projectId === projectId);
    let pauseScope = view.scope;
    if (!dynamic) {
      const journal = openSessionDatabase();
      const stamp = Date.now();
      const insert = (id, text) => {
        const time = Date.now();
        journal
          .prepare("INSERT INTO message VALUES(?,?,?,?,?)")
          .run(id, "ses_one", time, time, JSON.stringify({ role: "user" }));
        journal
          .prepare("INSERT INTO part VALUES(?,?,?,?,?,?)")
          .run(
            "prt_" + id,
            id,
            "ses_one",
            time,
            time,
            JSON.stringify({ type: "text", text }),
          );
        journal
          .prepare("UPDATE session SET time_updated=? WHERE id='ses_one'")
          .run(time);
      };
      insert("msg_reboot", "记住：白水冷链核验采用 TXT 格式");
      await sources(10);
      const writer = new DatabaseSync(path.join(data, "local-agent.sqlite3"), {
        timeout: 5000,
      });
      writer.exec(
        "CREATE TRIGGER reboot_block BEFORE INSERT ON task_memory_v1 BEGIN SELECT RAISE(ABORT, 'temporary rollback'); END",
      );
      try {
        assert.match(
          await query("ses_one", "记住：白水冷链核验采用 TXT 格式"),
          /自动重试/,
        );
      } finally {
        writer.exec("DROP TRIGGER reboot_block");
        writer.close();
      }
      const original = (await activity()).pending.find((p) =>
        p.text.includes("白水冷链"),
      );
      assert(original?.retrying);
      await stop();
      insert("msg_offline", "记住：未授权的离线内容采用 PDF 格式");
      await start();
      pauseScope = (await sources(10)).scope;
      const afterRestart = await get();
      assert.equal(primaryRule(afterRestart).active, false);
      assert(afterRestart.data.pendingSources.some((s) => s.id === op.id));
      const queue = (await activity()).pending;
      assert.equal(queue.length, 1);
      assert.equal(queue[0].retrying, false);
      assert.equal(queue[0].eventId, original.eventId);
      assert.notEqual(queue[0].token, original.token);
      const retry = {
        action: "retryRemember",
        sessionId: op.id,
        token: queue[0].token,
      };
      await memory(retry, view.scope, 409);
      await memory({ ...retry, token: original.token }, pauseScope, 409);
      assert.match((await memory(retry, pauseScope)).status, /已补存/);
      assert.equal(primaryRule(await get()).active, false);
      assert.deepEqual((await activity()).pending, []);
      const saved = (await list())[0];
      await memory(
        { action: "forget", id: saved.id, revision: saved.revision },
        pauseScope,
      );
      await stop();
      await start();
      pauseScope = (await sources(10)).scope;
      assert.deepEqual((await activity()).pending, []);
      await memory(retry, pauseScope, 409);
      assert.equal((await list()).length, 0);
      journal.exec(
        "DELETE FROM part WHERE id IN ('prt_msg_reboot','prt_msg_offline'); DELETE FROM message WHERE id IN ('msg_reboot','msg_offline')",
      );
      journal
        .prepare("UPDATE session SET time_updated=? WHERE id='ses_one'")
        .run(stamp);
      journal.close();
      console.log(
        "PASS local recovery persists across restarts without enabling automation, accepting offline instructions or restoring forgotten memory",
      );
    }
    if (dynamic) {
      assert.equal(primaryRule(await get()).active, true);
      await api(
        "/api/model-services",
        {
          id: service.id,
          revision: service.revision,
          name: "Published again",
          defaultModelId: model.id,
          models: [primary, model],
          routingPolicy: { enabled: true },
        },
        200,
        "PUT",
      );
      assert.equal(primaryRule(await get()).active, false);
      await memory(
        { action: "check", projectId, expected: smart.id },
        view.scope,
        409,
      );
    }
    await memory(
      { action: "pause", projectId, expected: smart.id },
      pauseScope,
    );
    assert.equal((await list()).length, 0);
    // Restore the original five-source fixture for the paging and IAM cases.
    for (const file of [
      "report-lifecycle.jsonl",
      "archive-1.jsonl",
      "archive-2.jsonl",
      "archive-copy-1.jsonl",
      "archive-copy-2.jsonl",
    ])
      renameSync(path.join(claude, file), path.join(root, file));
    await sources();
    await projectMaintenance(prompts);
    // A fresh process has no runtime grants. Recover only explicit consent,
    // never a removed project or a one-time rescan request.
    {
      const consent = async (snapshot) => {
        const request = {
          action: "configure",
          expected: primaryRule(snapshot).id,
          persistent: true,
          config: {
            projectId,
            agents: ["claude"],
            organizer: snapshot.data.services[0].id,
            recipients: [],
            futureOnly: true,
            confirmedOnly: true,
          },
        };
        await memory(
          { ...request, reprocessHistory: true },
          snapshot.scope,
          400,
        );
        await memory(request, snapshot.scope);
        const saved = primaryRule(await get());
        assert(saved.active && saved.persistent);
        await memory(request, snapshot.scope, 409);
        return saved;
      };
      const saved = await consent(await get());
      const sent = prompts.length;
      await stop();
      await start();
      const restarted = await sources();
      let resumed;
      for (let i = 0; i < 80; i++) {
        resumed = primaryRule(await get());
        if (resumed.active) break;
        assert(resumed.restoring && resumed.persistent);
        assert.equal(resumed.status, "正在恢复自动记忆");
        await delay(150);
      }
      assert(resumed.active && resumed.persistent, "renew project consent");
      assert.equal(resumed.restoring, false);
      assert.equal(resumed.id, saved.id);
      assert.equal(resumed.since, saved.since);
      assert.deepEqual(resumed.config, saved.config);
      assert.equal(prompts.length, sent);
      const pause = { action: "pause", projectId, expected: saved.id };
      await memory(pause, view.scope, 409);
      await memory(pause, restarted.scope);
      const paused = primaryRule(await get());
      assert(!paused.persistent && !paused.restoring);
      await stop();
      await start();
      await sources();
      assert.equal(primaryRule(await get()).active, false);
      await consent(await get());
      await api(
        "/api/project-visibility",
        { projectId, hidden: true },
        200,
        "PUT",
      );
      await api(
        "/api/project-visibility",
        { projectId, hidden: false },
        200,
        "PUT",
      );
      const hidden = primaryRule(await get());
      assert(!hidden.persistent && !hidden.active);
      await consent(await get());
      await enable(false);
      await enable(true);
      const disabled = primaryRule(await get());
      assert(!disabled.persistent && !disabled.active);
      console.log(
        "PASS persistent memory restart, exact scope, pause, project hide and plugin disable",
      );
    }
    console.log(
      "PASS automatic memory • isolated model service, source attribution, OpenCode and Hermes gateways, relevance, decision review, replacement, withdrawal, pause and malformed output",
    );
  } finally {
    upstream.closeAllConnections();
    upstream.close();
  }
}
try {
  mkdirSync(path.join(home, ".config/opencode"), { recursive: true });
  writeFileSync(path.join(home, ".config/opencode/opencode.json"), "{}\n");
  await start();
  const list = { action: "list", query: "" };
  await memory(list, undefined, 409);
  const cache = path.join(data, "task-memory-models");
  const models = (action = "modelStatus", scope, expected) =>
    api(endpoint + "/models", { action: { action }, scope }, expected);
  await models("modelStatus", undefined, 409);
  assert(!existsSync(cache), "disabled task memory must not prepare models");
  await enable(true);
  // The isolated vault never contacts the model host. A failed download
  // must allow a deliberate retry without disabling normal memory operations.
  const modelStatus = async () => {
    for (let i = 0; i < 40; i++) {
      const view = await models();
      if (view.data.phase !== "checking") return view;
      await delay(50);
    }
    throw Error("model preparation did not settle");
  };
  const initial = await modelStatus();
  if (initial.data.phase !== "unsupported") {
    assert.equal(initial.data.phase, "failed");
    assert.equal(initial.data.model, "E5");
    assert(existsSync(cache));
    await models("retryModels", "stale", 409);
    const queued = await models("retryModels", initial.scope);
    assert.equal(queued.data.phase, "checking");
    assert.equal((await modelStatus()).data.phase, "failed");
  }
  const first = await sources();
  let scope = first.scope;
  const selected = first.data.items
    .filter((s) => s.project === "alpha")
    .map((s) => s.id);
  assert.equal(selected.length, 4);
  await automation(
    first.data.items.find((s) => s.project === "alpha").projectId,
  );
  scope = (await sources()).scope;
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
  const stale = candidates.find(
    (c) => c.author === "用户" && c.text.includes("CSV"),
  );
  assert(stale);
  const ref = await memory(
    {
      ...save,
      entries: [
        ...entries,
        {
          key: stale.key,
          kind: stale.kind,
          text: "旧约定 CSV，标记 RETIRED42，有效至 2001-01-01",
        },
      ],
    },
    scope,
  );
  const read = { action: "read", ...ref };
  const highlights = { action: "highlights", versions: [ref] };
  await memory(highlights, undefined, 409);
  await memory({ ...highlights, versions: Array(51).fill(ref) }, scope, 400);
  const overview = (await memory(highlights, scope)).data.items;
  assert.equal(overview[0].verified, true);
  assert.equal(overview[0].excerpt.kind, "decision");
  assert.match(overview[0].excerpt.text, /JSON/);
  assert.doesNotMatch(
    JSON.stringify(overview),
    /RETIRED42|CSV|已经完成|samplecredential|private-project/,
  );
  const summary = (await memory(list, scope)).data.items[0];
  assert.equal(summary.group, "agreement");
  assert.equal(summary.excerpt, undefined);
  // The stored revision alone cannot authorize showing text from changed evidence.
  const firstSource = path.join(claude, "test-0.jsonl");
  try {
    writeFileSync(
      firstSource,
      original.toString().replace("请导出账单", "临时会话：不再整理"),
    );
    const changed = (await memory(highlights, scope)).data.items[0];
    assert.equal(changed.verified, undefined);
    assert.equal(changed.excerpt, undefined);
    assert.equal(changed.previous, undefined);
  } finally {
    writeFileSync(firstSource, original);
  }
  const result = await memory(read, scope);
  assert.deepEqual(result.data.expiredKeys, [stale.key]);
  assert.doesNotMatch(result.data.handoff, /RETIRED42/);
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
  assert.equal(
    (
      await call(config, "tools/call", {
        name: "memory_search",
        arguments: { query: "RETIRED42" },
      })
    ).result.content[0].text,
    "没有匹配的任务记忆",
  );
  await memory({ action: "revoke", ...ref }, scope);
  await call(config, "tools/call", handoff, 401);
  config = await share();
  const projectId = result.data.task.projectId;
  await api("/api/project-visibility", { projectId, hidden: true }, 200, "PUT");
  const hidden = await memory(list);
  await memory(highlights, hidden.scope, 409);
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
  await models("retryModels", initial.scope, 409);
  await enable(true);
  await models("retryModels", initial.scope, 409);
  await call(config, "tools/call", handoff, 403);
  scope = (await memory(list)).scope;
  config = await share();
  const newRef = await memory(
    { ...save, ...ref, title: "修订后的任务" },
    scope,
  );
  await call(config, "tools/call", handoff, 401);
  await memory({ ...save, ...ref }, scope, 409);
  await memory(highlights, scope, 409);
  const privateId = first.data.items.find((s) => s.project === "beta").id;
  await memory({ action: "makeTemporary", sessionId: privateId }, scope);
  const excluded = (
    await memory({ action: "sessionActivity", sessionId: privateId })
  ).data;
  assert.equal(excluded.temporary, true);
  assert.deepEqual(excluded.changes, []);
  assert.equal(excluded.usage, null);
  assert.equal(excluded.command, null);
  await memory({ action: "preview", sessionIds: [privateId] }, scope, 409);
  const disabled = await memory(
    { action: "setAutomaticUse", ...newRef, stamp: null, paused: true },
    scope,
  );
  await stop();
  await start();
  scope = (await sources(4)).scope;
  assert(
    (await memory({ action: "automation", sessionId: privateId })).data.session
      .temporary,
  );
  await memory({ action: "preview", sessionIds: [privateId] }, scope, 409);
  assert.deepEqual(
    (await memory({ action: "read", ...newRef }, scope)).data.autoUse,
    disabled,
  );
  await memory(
    {
      action: "setAutomaticUse",
      ...newRef,
      stamp: disabled.stamp,
      paused: false,
    },
    scope,
  );
  console.log("PASS project pause survives restart and can be restored");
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
