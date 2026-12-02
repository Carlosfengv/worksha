import assert from "node:assert/strict";
import { execFile } from "node:child_process";
import { randomUUID } from "node:crypto";
import { mkdirSync, readFileSync } from "node:fs";
import path from "node:path";
import { promisify } from "node:util";
import { fixtureClaudeCredential } from "./service-keychain.mjs";

export async function verifyClaudeBinding({
  source,
  data,
  clientRequest,
  hostRequests,
  service,
  memberId,
  quota,
  grant,
  disconnect,
  reconnect,
  restart,
  awaitValue,
}) {
  const configDir = path.join(source, ".claude");
  const configFile = path.join(configDir, "settings.json");
  const original = readFileSync(configFile);
  const { storeId, namespaceId } = await clientRequest(
    "/api/local-tokens/protocol",
  );
  const status = await clientRequest("/api/provider-status");
  const config = status.configs.find(
    (entry) => entry.agentId === "claude" && entry.path === configFile,
  );
  assert(config, "Expected Claude Code config in the isolated source");
  assert.match(service.bindingTargetId, /^iam-client-[a-f0-9]{64}$/);
  const body = {
    operation: { storeId, namespaceId, operationId: randomUUID() },
    expectedRevision: config.revision,
    bindingTargetId: service.bindingTargetId,
    model: service.model,
  };
  const prepare = () => clientRequest("/api/iam-client/bindings", { body });
  const preview = await prepare();
  assert.equal(preview.state, "pending");
  assert.equal(preview.before.path, configFile);
  assert.equal((await prepare()).id, preview.id);
  assert.deepEqual(readFileSync(configFile), original);
  assert.equal(readFileSync(preview.backupPath, "utf8").slice(0, 4), "LAC2");

  const apply = (id, status = 200) =>
    clientRequest(`/api/provider-switches/${id}/apply`, { body: {}, status });
  await grant(false);
  assert.equal(
    (await apply(preview.id, 409)).code,
    "iam_client_service_changed",
  );
  assert.deepEqual(readFileSync(configFile), original);
  await grant(true);
  await apply(preview.id);
  const settings = JSON.parse(readFileSync(configFile, "utf8"));
  assert.equal(settings.env.FIXTURE_KEEP, "yes");
  assert.deepEqual(settings.permissions.allow, ["Read"]);
  assert.equal(settings.env.ANTHROPIC_BASE_URL, preview.routing.localEndpoint);
  assert.match(
    settings.env.ANTHROPIC_BASE_URL,
    /^http:\/\/127\.0\.0\.1:\d+\/gateway\//,
  );
  assert.equal(settings.model, service.model);
  assert.equal(settings.env.ANTHROPIC_DEFAULT_MODEL, service.model);
  assert.equal(
    settings.env.CLAUDE_CODE_MAX_CONTEXT_TOKENS,
    String(service.capabilities.contextWindow),
  );
  assert.equal(
    settings.env.CLAUDE_CODE_MAX_OUTPUT_TOKENS,
    String(service.capabilities.maxOutputTokens),
  );
  assert(!JSON.stringify(settings).includes("iam_model_"));
  const token = fixtureClaudeCredential(settings, data);
  const call = async (status) => {
    const response = await fetch(
      settings.env.ANTHROPIC_BASE_URL + "/v1/messages",
      {
        method: "POST",
        headers: { "content-type": "application/json", "x-api-key": token },
        body: JSON.stringify({
          model: service.model,
          max_tokens: 24,
          messages: [{ role: "user", content: "Fixture authorization check." }],
        }),
        signal: AbortSignal.timeout(10000),
      },
    );
    assert.equal(response.status, status, await response.text());
  };

  await restart();
  await call(401);
  await reconnect();

  const project = path.join(source, "project");
  mkdirSync(project, { mode: 0o700 });
  const options = {
    cwd: project,
    env: {
      PATH: process.env.PATH,
      CLAUDE_CONFIG_DIR: configDir,
      CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC: "1",
      DISABLE_TELEMETRY: "1",
      DISABLE_ERROR_REPORTING: "1",
      DISABLE_AUTOUPDATER: "1",
    },
    timeout: 20000,
  };
  const run = promisify(execFile);
  const claude = process.env.LOCAL_AGENT_TEST_CLAUDE_BINARY ?? "claude";
  const { stdout: version } = await run(claude, ["--version"], options);
  const rows = (response) =>
    Array.isArray(response) ? response : response.items;
  const previousHostIds = new Set(
    rows(await hostRequests()).map(({ id }) => id),
  );
  const previousQuota = (await quota()).daily.used;
  const { stdout } = await run(
    claude,
    [
      "-p",
      "Reply using the local fixture.",
      "--setting-sources",
      "user",
      "--tools",
      "Read",
      "--strict-mcp-config",
      "--no-session-persistence",
      "--disable-slash-commands",
      "--max-turns",
      "1",
      "--output-format",
      "json",
    ],
    options,
  );
  const result = JSON.parse(stdout);
  assert.equal(result.is_error, false);
  assert.match(result.result, /^(FAST|SLOW)_OK$/);
  const measured = (row) =>
    row.status === "success" &&
    row.usage.inputTokens === 10 &&
    row.usage.outputTokens === 2 &&
    row.ttftMs > 0;
  const clientRows = await awaitValue(
    async () => rows(await clientRequest("/api/requests")),
    (list) =>
      list.some(
        (row) =>
          row.agentProductId === "claude-code-cli" &&
          row.model === service.model &&
          measured(row),
      ),
    "Missing Claude Code usage and first-token timing on the Client",
  );
  const hostRows = await awaitValue(
    async () =>
      rows(await hostRequests()).filter(
        (row) =>
          !previousHostIds.has(row.id) && row.client?.id === `iam:${memberId}`,
      ),
    (list) => list.some(measured),
    "Missing the member's Host usage and timing",
  );
  const billed = hostRows.reduce(
    (total, row) => total + (row.usage.totalTokens ?? 0),
    0,
  );
  assert.equal((await quota()).daily.used - previousQuota, billed);
  assert(billed >= 12);
  assert.equal((await quota()).daily.reserved, 0);

  await grant(false);
  await call(403);
  await grant(true);
  await disconnect();
  await call(401);
  await reconnect();
  const restore = await clientRequest(
    `/api/provider-switches/${preview.id}/restore`,
    {
      body: {},
    },
  );
  assert.equal(restore.state, "pending");
  assert.deepEqual(JSON.parse(readFileSync(configFile, "utf8")), settings);
  await apply(restore.id);
  assert.deepEqual(readFileSync(configFile), original);
  await call(403);
  assert.equal((await quota()).daily.used, previousQuota + billed);

  console.log(
    `Verified ${version.trim()} through the isolated Client and Host: binding reused after Client restart and re-login, ${clientRows.filter(measured).length} measured Client request(s), ${billed} fixture tokens charged, revoked and disconnected requests blocked, original config restored byte for byte.`,
  );
}
