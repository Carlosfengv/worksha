import assert from "node:assert/strict";
import { execFile } from "node:child_process";
import { randomUUID } from "node:crypto";
import {
  existsSync,
  mkdirSync,
  readFileSync,
  statSync,
  writeFileSync,
} from "node:fs";
import path from "node:path";
import { promisify } from "node:util";
import { fixtureClaudeCredential } from "./service-keychain.mjs";

const opencodeComment = "// Preserve the user's OpenCode comment.\n";

export function seedBindingConfig(
  source,
  agentId,
  { singleConfig = false } = {},
) {
  const isOpenCode = agentId === "opencode";
  const directory = path.join(
    source,
    isOpenCode ? ".config/opencode" : ".claude",
  );
  mkdirSync(directory, { recursive: true, mode: 0o700 });
  const file = path.join(
    directory,
    isOpenCode ? "opencode.jsonc" : "settings.json",
  );
  if (isOpenCode && !singleConfig) {
    writeFileSync(
      path.join(directory, "opencode.json"),
      '{"$schema":"https://opencode.ai/config.json","enabled_providers":["fixture-preserved"],"share":"disabled"}\n',
      { mode: 0o600 },
    );
  }
  writeFileSync(
    file,
    isOpenCode
      ? opencodeComment +
          JSON.stringify({
            $schema: "https://opencode.ai/config.json",
            permission: { "*": "deny" },
            autoupdate: false,
            ...(singleConfig
              ? { enabled_providers: ["fixture-preserved"] }
              : {}),
          }) +
          "\n"
      : '{"permissions":{"allow":["Read"]},"env":{"FIXTURE_KEEP":"yes"}}\n',
    { mode: 0o600 },
  );
  return file;
}

function readBinding(file, data, service, localEndpoint, agentId) {
  const source = readFileSync(file, "utf8");
  assert(!source.includes("iam_model_") && !source.includes("iam_session_"));
  const { contextWindow, maxOutputTokens, tools } = service.capabilities;
  if (agentId === "opencode") {
    assert(
      source.includes(opencodeComment),
      "The OpenCode JSONC comment was lost",
    );
    const settings = JSON.parse(source.replace(opencodeComment, ""));
    assert.deepEqual(settings.permission, { "*": "deny" });
    const [group, alias] = settings.model.split("/");
    assert.equal(alias, service.model);
    assert.equal(settings.small_model, settings.model);
    assert.deepEqual(settings.enabled_providers, ["fixture-preserved", group]);
    const provider = settings.provider[group];
    assert.equal(provider.npm, "@ai-sdk/anthropic");
    assert.equal(provider.options.baseURL, localEndpoint + "/v1");
    assert.match(provider.options.apiKey, /^[0-9a-f]{32}$/);
    assert.equal(statSync(file).mode & 0o777, 0o600);
    const model = provider.models[alias];
    assert.deepEqual(model.limit, {
      context: contextWindow,
      output: maxOutputTokens,
    });
    assert.equal(model.tool_call, tools);
    assert.equal(model.reasoning, false);
    return provider.options.apiKey;
  }
  const settings = JSON.parse(source);
  assert.equal(settings.env.FIXTURE_KEEP, "yes");
  assert.deepEqual(settings.permissions.allow, ["Read"]);
  assert.equal(settings.env.ANTHROPIC_BASE_URL, localEndpoint);
  assert.equal(settings.model, service.model);
  assert.equal(settings.env.ANTHROPIC_DEFAULT_MODEL, service.model);
  assert.equal(
    settings.env.CLAUDE_CODE_MAX_CONTEXT_TOKENS,
    String(contextWindow),
  );
  assert.equal(
    settings.env.CLAUDE_CODE_MAX_OUTPUT_TOKENS,
    String(maxOutputTokens),
  );
  return fixtureClaudeCredential(settings, data);
}

export async function runFixtureAgent(
  source,
  configDir,
  agentId,
  openCodeReply = /^(FAST|SLOW)_OK$/,
) {
  const isOpenCode = agentId === "opencode";
  const project = path.join(source, "project");
  mkdirSync(project, { mode: 0o700 });
  const env = isOpenCode
    ? {
        XDG_CONFIG_HOME: path.join(source, ".config"),
        XDG_DATA_HOME: path.join(source, "opencode-data"),
        XDG_STATE_HOME: path.join(source, "opencode-state"),
        XDG_CACHE_HOME: path.join(source, "opencode-cache"),
        OPENCODE_TEST_HOME: source,
        OPENCODE_DISABLE_AUTOUPDATE: "1",
        OPENCODE_DISABLE_FREE_MODELS: "1",
        OPENCODE_DISABLE_MODELS_FETCH: "1",
        OPENCODE_DISABLE_LSP_DOWNLOAD: "1",
        OPENCODE_DISABLE_DEFAULT_PLUGINS: "1",
        OPENCODE_DISABLE_PROJECT_CONFIG: "1",
        OPENCODE_DISABLE_EXTERNAL_SKILLS: "1",
        OPENCODE_DISABLE_CLAUDE_CODE: "1",
        OPENCODE_DISABLE_SHARE: "1",
      }
    : {
        CLAUDE_CONFIG_DIR: configDir,
        CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC: "1",
        DISABLE_TELEMETRY: "1",
        DISABLE_ERROR_REPORTING: "1",
        DISABLE_AUTOUPDATER: "1",
      };
  const options = {
    cwd: project,
    env: { ...env, PATH: process.env.PATH },
    timeout: 25000,
  };
  const run = promisify(execFile);
  const binary = isOpenCode
    ? (process.env.LOCAL_AGENT_TEST_OPENCODE_BINARY ?? "opencode")
    : (process.env.LOCAL_AGENT_TEST_CLAUDE_BINARY ?? "claude");
  const { stdout: version } = await run(binary, ["--version"], options);
  const message = "Reply using the local fixture.";
  const help = isOpenCode
    ? (await run(binary, ["run", "--help"], options)).stdout
    : "";
  const args = isOpenCode
    ? [
        "run",
        help.includes("--standalone") ? "--standalone" : "--pure",
        "--format",
        "json",
        message,
      ]
    : [
        "-p",
        message,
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
      ];
  const invocation = run(binary, args, options);
  // OpenCode combines the positional prompt with stdin when it is piped.
  invocation.child.stdin.end();
  const { stdout, stderr } = await invocation;
  if (isOpenCode) {
    const events = stdout
      .trim()
      .split("\n")
      .filter(Boolean)
      .map((line) => JSON.parse(line));
    const text = events
      .filter((entry) => entry.type === "text")
      .map(({ part }) => part.text)
      .join("");
    assert.match(text, openCodeReply, stderr || JSON.stringify(events));
    assert(!events.some((entry) => entry.type === "error"));
  } else {
    const result = JSON.parse(stdout);
    assert.equal(result.is_error, false);
    assert.match(result.result, /^(FAST|SLOW)_OK$/);
  }
  return version.trim();
}

export async function verifyAgentBinding({
  agentId,
  source,
  data,
  configFile,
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
  const original = readFileSync(configFile);
  const lowerConfig = path.join(path.dirname(configFile), "opencode.json");
  const baseFile =
    agentId === "opencode" && existsSync(lowerConfig) ? lowerConfig : null;
  const base = baseFile && readFileSync(baseFile);
  const { storeId, namespaceId } = await clientRequest(
    "/api/local-tokens/protocol",
  );
  const status = await clientRequest("/api/provider-status");
  const config = status.configs.find(
    (entry) => entry.agentId === agentId && entry.path === configFile,
  );
  assert(config, "Expected the selected agent config in the isolated source");
  assert.match(service.bindingTargetId, /^iam-client-[a-f0-9]{64}$/);
  const body = {
    operation: { storeId, namespaceId, operationId: randomUUID() },
    // Exercise the existing Claude Code contract with no agent selection.
    ...(agentId === "opencode" ? { agentId } : {}),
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
  const installed = readFileSync(configFile);
  const { localEndpoint } = preview.routing;
  assert.match(localEndpoint, /^http:\/\/127\.0\.0\.1:\d+\/gateway\//);
  const token = readBinding(configFile, data, service, localEndpoint, agentId);
  if (baseFile) assert.deepEqual(readFileSync(baseFile), base);
  const call = async (status) => {
    const response = await fetch(localEndpoint + "/v1/messages", {
      method: "POST",
      headers: { "content-type": "application/json", "x-api-key": token },
      body: JSON.stringify({
        model: service.model,
        max_tokens: 24,
        messages: [{ role: "user", content: "Fixture authorization check." }],
      }),
      signal: AbortSignal.timeout(10000),
    });
    assert.equal(response.status, status, await response.text());
  };

  await restart();
  await call(401);
  await reconnect();

  const rows = (response) =>
    Array.isArray(response) ? response : response.items;
  const previousHostIds = new Set(
    rows(await hostRequests()).map(({ id }) => id),
  );
  const previousQuota = (await quota()).daily.used;
  const version = await runFixtureAgent(
    source,
    path.dirname(configFile),
    agentId,
  );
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
          row.agentId === agentId &&
          (agentId !== "claude" || row.agentProductId === "claude-code-cli") &&
          row.model === service.model &&
          measured(row),
      ),
    "Missing usage and first-token timing from the selected agent on the Client",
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
  assert.deepEqual(readFileSync(configFile), installed);
  await apply(restore.id);
  assert.deepEqual(readFileSync(configFile), original);
  if (baseFile) assert.deepEqual(readFileSync(baseFile), base);
  await call(403);
  assert.equal((await quota()).daily.used, previousQuota + billed);

  console.log(
    `Verified ${agentId} ${version} through the isolated Client and Host: binding reused after Client restart and re-login, ${clientRows.filter(measured).length} measured Client request(s), ${billed} fixture tokens charged, revoked and disconnected requests blocked, original config restored byte for byte.`,
  );
}
