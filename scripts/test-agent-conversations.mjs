// Offline admission checks. No production home, executable, credentials or model.
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { randomUUID } from "node:crypto";
import { once } from "node:events";
import {
  existsSync,
  mkdirSync,
  mkdtempSync,
  realpathSync,
  writeFileSync,
} from "node:fs";
import path from "node:path";
import { createInterface } from "node:readline";

const scratch = process.env.LOCAL_AGENT_TEST_SCRATCH;
assert.ok(scratch, "Run pnpm test:agent-conversations");
const root = realpathSync(mkdtempSync(path.join(scratch, "conversations-")));
const home = path.join(root, "home");
const data = path.join(root, "data");
const directory = path.join(root, "project");
const bin = path.join(home, ".local/bin");
const marker = path.join(root, "unsigned-executed");
for (const dir of [directory, bin])
  mkdirSync(dir, { recursive: true, mode: 0o700 });
writeFileSync(path.join(bin, "claude"), `#!/bin/sh\ntouch "${marker}"\n`, {
  mode: 0o700,
});
const token = randomUUID(),
  run = randomUUID();
const child = spawn(
  process.env.LOCAL_AGENT_TEST_SERVICE_BINARY ??
    "target/debug/local-agent-service",
  ["--data-dir", data],
  {
    env: {
      HOME: home,
      PATH: bin + ":/usr/bin:/bin",
      LOCAL_AGENT_SOURCE_HOME: home,
      LOCAL_AGENT_SERVICE_TOKEN: token,
      WORKSHA_DESKTOP_RUN: run,
    },
    stdio: ["ignore", "pipe", "inherit"],
  },
);
const exited = once(child, "exit");
try {
  const ready = await createInterface({ input: child.stdout })
    [Symbol.asyncIterator]()
    .next();
  const base = "http://127.0.0.1:" + JSON.parse(ready.value).port + "/api/";
  const request = async (
    route,
    body,
    expected = 200,
    desktop = run,
    method = body ? "POST" : "GET",
  ) => {
    const response = await fetch(base + route, {
      method,
      body: JSON.stringify(body),
      headers: {
        Authorization: "Bearer " + token,
        "Content-Type": "application/json",
        "x-worksha-run": desktop,
      },
    });
    const result = await response.text();
    assert.equal(response.status, expected, result.slice(0, 240));
    return result && response.headers.get("Content-Type")?.includes("json")
      ? JSON.parse(result)
      : null;
  };
  const input = { kind: "prepare", agent: "opencode", directory };
  const route = "workbench/conversation";
  async function enable(enabled) {
    const p = await request("builtin-plugins");
    await request("builtin-plugins/changes", {
      operationId: randomUUID(),
      storeId: p.storeId,
      expectedRevision: p.revision,
      expectedGeneration: p.host.generation,
      composition: {
        ...p.composition,
        optedInPluginIds: enabled ? ["builtin.workbench"] : [],
      },
    });
  }
  assert.equal((await request(route, input, 409)).code, "plugin_disabled");
  assert.ok(!existsSync(path.join(data, "workbench")));
  const catalog = { kind: "models", agent: "opencode" };
  assert.equal((await request(route, catalog, 409)).code, "plugin_disabled");
  await enable(true);
  assert.deepEqual(await request(route, catalog), []);
  await request(route, catalog, 403, randomUUID());
  await request(route, { ...catalog, endpoint: "https://example.org" }, 422);
  await request(route, { ...input, choice: "deepseek-flash" }, 409);
  await request(route, { ...input, handoff: true }, 409);
  await request(
    route,
    {
      ...input,
      sessionId: "opencode:ses_untrusted",
      choice: "a".repeat(64),
      directory: undefined,
    },
    409,
  );
  assert.equal(
    (await request(route, input, 403, randomUUID())).code,
    "desktop_required",
  );
  assert.equal(
    (await request("workbench/tasks", undefined, 409)).code,
    "plugin_disabled",
  );
  await request(
    route,
    { ...input, command: "--dangerously-skip-permissions" },
    422,
  );
  await request(route, { ...input, agent: "unknown" }, 422);
  await request(route, { ...input, directory: home }, 409);
  await request(route, { ...input, sessionId: "opencode:ses_fake" }, 409);
  await request(
    route,
    {
      kind: "send",
      permit: randomUUID(),
      operationId: randomUUID(),
      text: "offline",
      revision: 0,
    },
    409,
  );
  assert.match((await request(route, input, 409)).message, /OpenCode/);
  assert.match(
    (await request(route, { ...input, agent: "claude" }, 409)).message,
    /签名/,
  );
  assert.ok(
    !existsSync(marker),
    "unsigned CLI must not be executed even for --version",
  );
  await request(
    "session-sources",
    { agentId: "opencode", enabled: false },
    200,
    run,
    "PUT",
  );
  assert.match((await request(route, input, 409)).message, /授权/);
  assert.match((await request(route, catalog, 409)).message, /授权/);
  await enable(false);
  assert.equal((await request(route, input, 409)).code, "plugin_disabled");
  console.log(
    "Conversation admission passed for opt-in, desktop identity, unsafe arguments, unverified CLI, missing service, revocation, legacy routes and stale permits.",
  );
} finally {
  child.kill("SIGTERM");
  await exited;
}
