// Isolated model-service acceptance. --claude exercises the installed CLI using
// only a temporary helper, two sandbox files and the loopback Messages fixture.
// --opencode runs the isolated CLI against the upgraded default alias during an outage.
import assert from "node:assert/strict";
import { execFile, spawn } from "node:child_process";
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
import http from "node:http";
import { tmpdir } from "node:os";
import path from "node:path";
import { createInterface } from "node:readline";
import { promisify } from "node:util";
import {
  cleanFixtureKeychain,
  fixtureClaudeCredential,
} from "./fixtures/service-keychain.mjs";

const cli = process.argv.includes("--claude");
const openCodeCli = process.argv.includes("--opencode");
assert(!(cli && openCodeCli), "Run each CLI with its own temporary profile");
const root = realpathSync(mkdtempSync(path.join(tmpdir(), "worksha-context-")));
const home = path.join(root, "home");
const data = path.join(root, "data");
const project = path.join(home, "project");
const alias = "local-agent-default";
const token = randomUUID();
const calls = [];
let service, fault, toolTurn;
let unloaded = false;
let catalogReads = 0;
let catalogFault;
async function serve(request, response) {
  if (request.method === "GET" && request.url.endsWith("/models")) {
    assert(!request.headers.authorization && !request.headers["x-api-key"]);
    catalogReads++;
    if (catalogFault === "unsupported") {
      response.writeHead(404).end();
      return;
    }
    if (catalogFault === "slow") {
      await new Promise((resolve) => setTimeout(resolve, 800));
    }
    response.writeHead(200, { "content-type": "application/json" });
    response.end(
      JSON.stringify({
        data: unloaded ? [] : [{ id: "qwen4" }, { id: "deepseek-flash" }],
      }),
    );
    return;
  }
  let raw = "";
  for await (const chunk of request) raw += chunk;
  const body = JSON.parse(raw);
  const model = body.model;
  calls.push(body);
  if (fault?.model === model && fault.repeatTool) {
    response.writeHead(200, { "content-type": "application/json" });
    response.end(
      JSON.stringify({
        id: "msg_" + randomUUID(),
        type: "message",
        role: "assistant",
        model,
        content: [{ type: "tool_use", id: "new-id", name: "read", input: {} }],
        stop_reason: "tool_use",
        usage: { input_tokens: 99, output_tokens: 12 },
      }),
    );
    return;
  }
  if (fault?.model === model && (!fault.afterRead || toolTurn === 1)) {
    response.writeHead(fault.status, { "content-type": "application/json" });
    response.end(
      JSON.stringify({
        error: {
          type: "invalid_request_error",
          code: fault.code,
          message: "fixture",
        },
      }),
    );
    return;
  }
  const id = "msg_" + randomUUID();
  const useTool = toolTurn != null && toolTurn < 2;
  const stop_reason = useTool ? "tool_use" : "end_turn";
  const text = openCodeCli ? "FAST_OK" : "CONTEXT_OK";
  const usage = { input_tokens: 100, output_tokens: 15 };
  const message = {
    id,
    model,
    type: "message",
    role: "assistant",
    content: [],
    usage,
    stop_reason: null,
  };
  if (!body.stream) {
    response.writeHead(200, { "content-type": "application/json" });
    response.end(
      JSON.stringify({
        ...message,
        content: [{ type: "text", text }],
        stop_reason: "end_turn",
      }),
    );
    return;
  }
  const events = [
    { type: "message_start", message },
    {
      type: "content_block_start",
      index: 0,
      content_block: useTool
        ? { type: "tool_use", id: "toolu_" + toolTurn, name: "Read", input: {} }
        : { type: "text", text: "" },
    },
    {
      type: "content_block_delta",
      index: 0,
      delta: useTool
        ? {
            type: "input_json_delta",
            partial_json: JSON.stringify({
              file_path: path.join(project, "sample-" + toolTurn++ + ".txt"),
            }),
          }
        : { type: "text_delta", text },
    },
    { type: "content_block_stop", index: 0 },
    {
      type: "message_delta",
      delta: { stop_reason, stop_sequence: null },
      usage: { output_tokens: 15 },
    },
    { type: "message_stop" },
  ];
  response.writeHead(200, { "content-type": "text/event-stream" });
  response.end(
    events
      .map(
        (event) =>
          "event: " + event.type + "\ndata: " + JSON.stringify(event) + "\n\n",
      )
      .join(""),
  );
}
const server = http.createServer(serve);
const backup = http.createServer(serve);
const listen = (upstream, port = 0) =>
  new Promise((resolve) => upstream.listen(port, "127.0.0.1", resolve));
const stop = (upstream) =>
  new Promise((resolve) => {
    upstream.close(resolve);
    upstream.closeAllConnections();
  });
try {
  await listen(server);
  await listen(backup);
  const port = server.address().port;
  const desktop = path.join(
    home,
    "Library/Application Support/Claude-3p/configLibrary",
  );
  const profile = randomUUID();
  const files = {
    claude: path.join(home, ".claude/settings.json"),
    "claude-desktop": path.join(desktop, profile + ".json"),
    opencode: path.join(home, ".config/opencode/opencode.json"),
    codex: path.join(home, ".codex/config.toml"),
    hermes: path.join(home, ".hermes/config.yaml"),
  };
  if (!openCodeCli) mkdirSync(project, { recursive: true });
  for (const [id, file] of Object.entries(files)) {
    mkdirSync(path.dirname(file), { recursive: true });
    writeFileSync(
      file,
      id === "claude"
        ? '{"env":{"KEEP":"1"},"permissions":{"allow":["Read"]}}\n'
        : id === "hermes"
          ? "# preserved\nmodel:\n  provider: openrouter\n  default: original\n"
          : id === "codex"
            ? "# preserved\n"
            : "{}\n",
      { mode: 0o600 },
    );
  }
  writeFileSync(
    path.join(desktop, "_meta.json"),
    JSON.stringify({ appliedId: profile }),
    { mode: 0o600 },
  );
  const env = {
    ...process.env,
    LOCAL_AGENT_SOURCE_HOME: home,
    LOCAL_AGENT_SERVICE_TOKEN: token,
    LOCAL_AGENT_TEST_IDLE_AGENTS: "1",
  };
  if (cli) delete env.LOCAL_AGENT_TEST_MEMORY_VAULT;
  else env.LOCAL_AGENT_TEST_MEMORY_VAULT = "1";
  service = spawn(
    process.env.LOCAL_AGENT_TEST_SERVICE_BINARY ??
      "target/debug/local-agent-service",
    ["--data-dir", data],
    { env, stdio: ["ignore", "pipe", "inherit"] },
  );
  const ready = await Promise.race([
    once(createInterface({ input: service.stdout }), "line").then(([line]) =>
      JSON.parse(line),
    ),
    once(service, "exit").then(() => {
      throw Error("fixture service exited");
    }),
  ]);
  async function api(
    route,
    body,
    method = body === undefined ? "GET" : "POST",
    expectedStatus = 200,
  ) {
    const r = await fetch("http://127.0.0.1:" + ready.port + "/api/" + route, {
      method,
      headers: {
        Authorization: "Bearer " + token,
        "Content-Type": "application/json",
      },
      body: JSON.stringify(body),
      signal: AbortSignal.timeout(30000),
    });
    const result = await r.json();
    assert.equal(r.status, expectedStatus, route + " " + (result.code ?? ""));
    return result;
  }
  const models = [];
  for (const [model, contextWindow] of [
    ["qwen4", 32000],
    ["deepseek-flash", 128000],
  ]) {
    const providerId = "custom-" + randomUUID();
    const endpoint =
      "http://127.0.0.1:" + (model === "qwen4" ? port : backup.address().port);
    await api(
      "providers",
      {
        id: providerId,
        name: model,
        vendor: "custom",
        protocol: "messages",
        endpoint,
        // Only the primary was imported from a public catalog. The manually
        // configured fallback must not depend on that catalog's contents.
        modelCatalog:
          model === "qwen4"
            ? {
                endpoint,
                protocol: "messages",
                credentialRef: null,
                sourceUrl: endpoint + "/v1/models",
                fetchedAt: new Date().toISOString(),
              }
            : null,
        model,
        models: [model],
        configured: true,
        credentialRef: null,
        credentialLabel: null,
        revision: 0,
        category: "local",
      },
      "PUT",
    );
    assert.equal(
      (
        await api("providers/" + providerId + "/verify", {
          expectedRevision: 1,
          model,
        })
      ).state,
      "verified",
    );
    models.push({
      id: randomUUID(),
      name: model,
      providerId,
      model,
      capabilities: {
        contextWindow,
        maxOutputTokens: 8192,
        tools: true,
        thinking: false,
        inputModalities: ["text"],
      },
    });
  }
  const draft = {
    id: randomUUID(),
    name: "Mixed",
    defaultModelId: models[0].id,
    models,
    revision: 0,
    routingPolicy: { enabled: true, cooldownSeconds: 1 },
  };
  const published = await api("model-services", draft, "PUT");
  const storeId = (await api("model-services")).writeProtocol.storeId;
  const verifyMember = (model) =>
    api("model-service-members/verify", {
      storeId,
      providerId: model.providerId,
      expectedRevision: 1,
      model: model.model,
    });
  const availability = async () =>
    (await api("model-services")).availability[published.id];
  const plan = async (agentId) => {
    const config = (await api("provider-status")).configs.find(
      (c) => c.agentId === agentId,
    );
    const request = {
      agentId,
      expectedRevision: config.revision,
      serviceId: published.id,
      expectedServiceRevision: published.revision,
    };
    const result = await api("model-services/connection-plan", {
      ...request,
      storeId,
      sync: false,
    });
    assert.equal(result.capabilities.contextWindow, 128000, agentId);
    assert.equal(result.capabilities.maxOutputTokens, 8192);
    if (unloaded) {
      assert.deepEqual(
        result.availability,
        { state: "degraded", effectiveModelId: models[1].id },
        agentId,
      );
      assert.deepEqual(result.verification, [], agentId);
    }
    return { ...request, approval: result.approval, effect: result.effect };
  };
  const sid = () => "ses_" + randomUUID().replaceAll("-", "");
  const sender =
    (group) =>
    async (content, expected, options = {}, session = sid()) => {
      calls.length = 0;
      const res = await fetch(group.options.baseURL + "/messages", {
        method: "POST",
        headers: {
          "Content-Type": "application/json",
          Authorization: "Bearer " + group.options.apiKey,
          "x-opencode-session": session,
        },
        body: JSON.stringify({
          model: alias,
          messages: [{ role: "user", content }],
          max_tokens: 8192,
          ...options,
        }),
        signal: AbortSignal.timeout(30000),
      });
      const result = await res.json();
      assert.equal(res.status, expected, JSON.stringify(result).slice(0, 180));
      return calls.map((c) => c.model);
    };
  const large = "L".repeat(90000);
  async function traceFor(sized) {
    for (let retry = 0; retry < 40; retry++) {
      const dashboard = await api(
        "request-dashboard?agent=opencode&session=opencode%3A" + sized,
      );
      const row = dashboard.items.find(
        (r) => r.sessionId === "opencode:" + sized,
      );
      if (row) {
        const detail = await api(
          "request-detail?id=" + encodeURIComponent(row.id),
        );
        if (detail.routeTrace) {
          return { ...detail, observedId: row.id };
        }
      }
      await new Promise((resolve) => setTimeout(resolve, 100));
    }
    throw new Error("Model service trace did not settle");
  }
  const oldSession = sid();
  let observed;
  // Reproduce the pre-Adapter path. A native direct slot was hot-switched
  // to a service, retaining its 32K client file and only the default alias.
  let legacyFile;
  if (!cli) {
    const config = (await api("provider-status")).configs.find(
      (c) => c.agentId === "opencode",
    );
    const direct = await api("dynamic-connections", {
      agentId: "opencode",
      expectedRevision: config.revision,
      providerId: models[0].providerId,
      expectedProviderRevision: 1,
      model: models[0].model,
    });
    await api("provider-switches/" + direct.id + "/apply", {});
    legacyFile = readFileSync(files.opencode, "utf8");
    const old = JSON.parse(legacyFile);
    assert.equal(
      old.provider[old.model.split("/")[0]].models[alias].limit.context,
      32000,
    );
    assert.equal((await plan("opencode")).effect, "configure");
    const switched = await api("model-service-rebind", {
      bindingId: direct.routing.id,
      expectedGeneration: "1",
      serviceId: published.id,
      expectedServiceRevision: published.revision,
    });
    assert.equal(switched.attachment.catalogMode, "single_alias");
    assert.equal(switched.directorySyncRequired, true);
    const attached = (await api("model-services")).attachments.find(
      (a) => a.bindingId === direct.routing.id,
    );
    assert.equal(attached.attached, true);
    assert.equal(attached.directorySyncRequired, true);
    const oldSend = sender(old.provider[old.model.split("/")[0]]);
    assert.deepEqual(await oldSend(large, 200, {}, oldSession), [
      "deepseek-flash",
    ]);
    observed = (await traceFor(oldSession)).observedId;
    assert.equal(readFileSync(files.opencode, "utf8"), legacyFile);
  }
  if (!cli) {
    assert.equal((await availability()).state, "healthy");
    const { effect: previousEffect, ...originalRequest } =
      await plan("opencode");
    assert.equal(previousEffect, "configure");
    const assertBlocked = async () => {
      const denied = await api(
        "model-service-connections",
        originalRequest,
        "POST",
        400,
      );
      assert.equal(denied.code, "verification_required");
      assert.equal(readFileSync(files.opencode, "utf8"), legacyFile);
    };
    // Only temporary errors can waive a probe. Unverified access is never
    // converted into permission to route a conversation elsewhere.
    fault = { model: "qwen4", status: 401, code: "unauthorized" };
    assert.equal((await verifyMember(models[0])).failureCode, "probe_auth");
    assert.equal((await availability()).state, "unavailable");
    await assertBlocked();
    fault = null;
    assert.equal((await verifyMember(models[0])).state, "verified");
    const catalogOnly = (status = 200) =>
      api(
        "model-service-members/verify",
        {
          storeId,
          providerId: models[0].providerId,
          expectedRevision: 1,
          model: models[0].model,
          catalogOnly: true,
        },
        "POST",
        status,
      );
    // Even if the server comes back between planning and execution, a
    // metadata-only check must never send a prompt or assert recovery.
    calls.length = 0;
    await stop(server);
    assert.equal((await catalogOnly()).failureCode, "probe_network");
    assert.equal((await availability()).state, "degraded");
    await listen(server, port);
    assert.equal((await catalogOnly(400)).code, "verification_required");
    assert.equal((await availability()).state, "degraded");
    assert.deepEqual(calls, []);
    unloaded = true;
    assert.equal((await catalogOnly()).failureCode, "probe_model_unloaded");
    assert.deepEqual(calls, []);
    console.log(
      "Catalog-only checks sent zero inference requests for offline, online and unloaded local models",
    );
    assert.equal(
      (await verifyMember(models[0])).failureCode,
      "probe_model_unloaded",
    );
    assert.equal((await availability()).state, "degraded");
    assert.equal(
      (await verifyMember(models[1])).failureCode,
      "probe_model_unloaded",
    );
    assert.equal((await availability()).state, "unavailable");
    await assertBlocked();
    assert.deepEqual(calls, []);
    unloaded = false;
    assert.equal((await verifyMember(models[1])).state, "verified");
    unloaded = true;
    assert.equal((await availability()).state, "degraded");
  }
  // The real CLI needs its own temporary credential helper. Other adapters
  // use the test vault so active user applications remain undisturbed.
  for (const agent of cli ? ["claude"] : Object.keys(files)) {
    const { effect, ...request } = await plan(agent);
    assert.equal(effect, "configure");
    const txn = await api("model-service-connections", request);
    if (agent === "opencode") {
      assert.equal(readFileSync(files.opencode, "utf8"), legacyFile);
      assert(txn.backupPath.endsWith(".sealed"));
    }
    assert.equal(
      (await api("provider-switches/" + txn.id + "/apply", {})).state,
      "applied",
    );
    assert.equal((await plan(agent)).effect, "unchanged", agent);
  }
  const read = (id) => readFileSync(files[id], "utf8");
  const settings = JSON.parse(read("claude"));
  assert.equal(settings.env.KEEP, "1");
  assert.equal(settings.env.CLAUDE_CODE_MAX_CONTEXT_TOKENS, "128000");
  assert.equal(settings.env.CLAUDE_CODE_MAX_OUTPUT_TOKENS, "8192");
  if (cli) {
    assert(settings.env.ANTHROPIC_BASE_URL.startsWith("http://127.0.0.1:"));
    fixtureClaudeCredential(settings, data);
    for (let i = 0; i < 2; i++)
      writeFileSync(
        path.join(project, "sample-" + i + ".txt"),
        "SYNTHETIC_RESULT_" + i + "\n",
      );
    const prompt = path.join(project, "system.txt");
    writeFileSync(
      prompt,
      "Use Read to examine the requested synthetic files.\n".repeat(1900),
    );
    const options = {
      cwd: project,
      env: {
        // Match the IAM fixture. Redirect Claude's config, not the macOS
        // helper's login Keychain lookup.
        PATH: process.env.PATH,
        CLAUDE_CONFIG_DIR: path.dirname(files.claude),
        CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC: "1",
        DISABLE_TELEMETRY: "1",
        DISABLE_ERROR_REPORTING: "1",
        DISABLE_AUTOUPDATER: "1",
      },
      timeout: 90000,
    };
    const binary = process.env.LOCAL_AGENT_TEST_CLAUDE_BINARY ?? "claude";
    const version = (
      await promisify(execFile)(binary, ["--version"], options)
    ).stdout.trim();
    const runClaude = async (short = false) => {
      const child = promisify(execFile)(
        binary,
        [
          "-p",
          "Read sample-0.txt and sample-1.txt.",
          "--setting-sources",
          "user",
          "--tools",
          "Read",
          "--allowedTools",
          "Read",
          "--strict-mcp-config",
          "--disable-slash-commands",
          "--no-session-persistence",
          short ? "--system-prompt-file" : "--append-system-prompt-file",
          prompt,
          "--max-turns",
          "4",
          "--output-format",
          "json",
        ],
        options,
      );
      child.child.stdin.end();
      const { stdout } = await child.catch((error) => {
        if (error.code !== 1 || !error.stdout) throw error;
        return error;
      });
      return JSON.parse(stdout);
    };
    const primary = "qwen4";
    const backup = "deepseek-flash";
    for (const afterRead of [false, true]) {
      calls.length = 0;
      toolTurn = 0;
      if (afterRead) {
        writeFileSync(
          prompt,
          "Use Read to examine the requested synthetic files.\n",
        );
        fault = {
          model: primary,
          afterRead,
          status: 503,
          code: "overloaded_error",
        };
      }
      const result = await runClaude(afterRead);
      const rounds = calls.filter((body) =>
        body.tools?.some((t) => t.name === "Read"),
      );
      assert.equal(result.is_error, false);
      assert.equal(result.result, "CONTEXT_OK");
      const models = rounds.map((b) => b.model);
      assert.deepEqual(
        models,
        afterRead
          ? [primary, primary, backup, backup]
          : [backup, backup, backup],
      );
      // The rejected request and the first replacement must carry the same
      // completed Read. A new tool execution would introduce a third result.
      const toolResults = rounds.map((body) => {
        assert(
          JSON.stringify(body.system).includes("requested synthetic files"),
        );
        const results = body.messages
          .flatMap((m) => (Array.isArray(m.content) ? m.content : []))
          .filter((b) => b.type === "tool_result");
        for (const [j, r] of results.entries()) {
          assert.equal(r.tool_use_id, "toolu_" + j);
          assert(JSON.stringify(r.content).includes("SYNTHETIC_RESULT_" + j));
        }
        return results.length;
      });
      assert.deepEqual(toolResults, afterRead ? [0, 1, 1, 2] : [0, 1, 2]);
      assert.equal(toolTurn, 2);
      toolTurn = undefined;
      fault = null;
      console.log(JSON.stringify({ version, afterRead, models, toolResults }));
    }
    // The CLI must surface the first-turn refusal instead of attempting to
    // compact an empty history. No provider should see the oversized input.
    calls.length = 0;
    writeFileSync(prompt, "模拟项目说明。".repeat(9500));
    const blocked = await runClaude();
    assert.equal(blocked.is_error, true);
    assert.equal(blocked.num_turns, 1);
    assert.match(blocked.result, /暂无历史可压缩/);
    assert.doesNotMatch(
      blocked.result,
      /context window is full|not enough messages to compact/i,
    );
    assert.equal(calls.length, 0);
    console.log(
      JSON.stringify({
        initialOverBudget: true,
        turns: blocked.num_turns,
        upstreamCalls: calls.length,
      }),
    );
  } else {
    assert.equal(JSON.parse(read("claude-desktop")).inferenceModels.length, 3);
    const catalog = JSON.parse(
      read("codex").match(/^model_catalog_json = (".*")$/m)[1],
    );
    assert.deepEqual(
      JSON.parse(readFileSync(catalog)).models.map((m) => m.context_window),
      [128000, 32000, 128000],
    );
    const opencode = JSON.parse(read("opencode"));
    const group = opencode.provider[opencode.model.split("/")[0]];
    assert.equal(opencode.model, JSON.parse(legacyFile).model);
    assert.equal((await traceFor(oldSession)).observedId, observed);
    assert.equal(group.models[alias].limit.context, 128000);
    assert.equal(
      group.models["local-agent-model-" + models[0].id].limit.context,
      32000,
    );
    const hermes = read("hermes");
    assert(hermes.startsWith("# preserved"));
    assert.equal(hermes.match(/context_length: (\d+)/)[1], "128000");
    const getSync = async (agent) =>
      (await api("model-services")).attachments.find(
        (a) => a.agentId === agent && a.attached,
      ).directorySyncRequired;
    assert.equal(await getSync("opencode"), false);
    console.log(
      "Legacy 32K OpenCode single alias upgraded via preview and backup to 128K",
    );
    assert.equal(await getSync("hermes"), false);
    writeFileSync(
      files.hermes,
      hermes.replace("context_length: 128000", "context_length: 32000"),
    );
    assert.equal(await getSync("hermes"), true);
    const { effect, ...repair } = await plan("hermes");
    assert.equal(effect, "configure");
    const fixed = await api("model-service-connections", repair);
    assert.equal(
      (await api("provider-switches/" + fixed.id + "/apply", {})).state,
      "applied",
    );
    const synced = read("hermes");
    assert.equal(synced.match(/context_length: (\d+)/)[1], "128000");
    assert(synced.startsWith("# preserved"));
    assert.equal((await plan("hermes")).effect, "unchanged");
    assert.equal(await getSync("hermes"), false);
    assert.equal(await getSync("claude"), false);
    writeFileSync(
      files.claude,
      JSON.stringify({
        ...settings,
        env: { ...settings.env, CLAUDE_CODE_MAX_CONTEXT_TOKENS: "32000" },
      }),
    );
    assert.equal(await getSync("claude"), true);
    assert.equal((await plan("claude")).effect, "configure");
    writeFileSync(files.claude, JSON.stringify(settings, null, 2) + "\n");
    const baseline = Object.keys(files).map(read);
    console.log(
      "Five native adapters, shared output limit, explicit aliases and stale client detection passed",
    );
    const ask = sender(group);
    if (openCodeCli) {
      const { runFixtureAgent } =
        await import("./fixtures/iam-client-binding.mjs");
      const attachment = (await api("model-services")).attachments.find(
        (a) => a.agentId === "opencode" && a.attached,
      );
      assert.equal(group.options.baseURL, attachment.localEndpoint);
      assert.match(
        group.options.baseURL,
        /^http:\/\/127\.0\.0\.1:\d+\/gateway\/[a-z0-9-]+\/v1$/i,
      );
      calls.length = 0;
      const version = await runFixtureAgent(
        home,
        path.dirname(files.opencode),
        "opencode",
        /^【路由提示】本轮已切换至 deepseek-flash \/ deepseek-flash。\n\nFAST_OK$/,
      );
      const routed = calls.map((call) => call.model);
      assert(
        routed.length && routed.every((model) => model === "deepseek-flash"),
        JSON.stringify(routed),
      );
      assert.deepEqual(Object.keys(files).map(read), baseline);
      console.log(JSON.stringify({ version, offlinePrimary: true, routed }));
    }
    const paused = sid();
    const previousReads = catalogReads;
    const awaitCooldown = () =>
      new Promise((resolve) => setTimeout(resolve, 1100));
    await awaitCooldown();
    assert.deepEqual(await ask("offline", 200, {}, paused), ["deepseek-flash"]);
    assert.equal(catalogReads, previousReads + 1);
    assert.deepEqual(await ask("offline again", 200), ["deepseek-flash"]);
    assert.equal(catalogReads, previousReads + 1);
    assert.deepEqual(
      await ask("explicit offline model", 429, {
        model: "local-agent-model-" + models[0].id,
      }),
      [],
    );
    unloaded = false;
    await awaitCooldown();
    assert.deepEqual(await ask("recovery", 200), ["qwen4"]);
    assert.equal(catalogReads, previousReads + 2);
    const continued = [
      { role: "user", content: "offline" },
      {
        role: "assistant",
        content: [
          { type: "tool_use", id: "t-resume", name: "read", input: {} },
        ],
      },
      {
        role: "user",
        content: [
          { type: "tool_result", tool_use_id: "t-resume", content: "result" },
        ],
      },
    ];
    assert.deepEqual(await ask("", 200, { messages: continued }, paused), [
      "deepseek-flash",
    ]);
    assert.deepEqual(
      await ask(
        "",
        200,
        {
          messages: [
            ...continued,
            { role: "assistant", content: "ok" },
            { role: "user", content: "new" },
          ],
        },
        paused,
      ),
      ["qwen4"],
    );
    assert.equal(catalogReads, previousReads + 3);
    assert.deepEqual(Object.keys(files).map(read), baseline);
    console.log(
      "Offline primary skipped, guarded recovery and pinned continuation passed without a client rewrite",
    );
    assert.equal(
      (await availability()).state,
      "healthy",
      "Only real gateway success restores health",
    );
    assert.equal((await plan("opencode")).effect, "unchanged");
    assert.deepEqual(await ask("short", 200), ["qwen4"]);
    const coldCatalog = sid();
    unloaded = true;
    const beforeEmpty = catalogReads;
    assert.deepEqual(await ask("empty catalog", 200, {}, coldCatalog), [
      "deepseek-flash",
    ]);
    assert.equal(catalogReads, beforeEmpty + 1);
    const missing = await traceFor(coldCatalog);
    assert.equal(missing.request.attempts.length, 1);
    assert.equal(
      missing.request.attempts[0].routing.service.fallbackReason,
      "local_model_not_loaded",
    );
    assert.equal(
      missing.routeTrace.decisions[0].reason,
      "local-model-not-loaded",
    );
    // An absent or tardy catalog says nothing about availability.
    for (catalogFault of ["unsupported", "slow"]) {
      assert.deepEqual(await ask("ambiguous catalog", 200), ["qwen4"]);
    }
    catalogFault = undefined;
    unloaded = false;
    assert.deepEqual(await ask("model loaded", 200), ["qwen4"]);
    console.log(
      "An empty public catalog skipped the primary without inference. Slow or unsupported catalogs did not veto it.",
    );
    assert.deepEqual(await ask("size", 200, { system: "a".repeat(66000) }), [
      "deepseek-flash",
    ]);
    const sized = sid();
    assert.deepEqual(await ask(large, 200, {}, sized), ["deepseek-flash"]);
    const trace = await traceFor(sized);
    assert.equal(trace?.request.attempts.length, 1);
    assert(
      trace.routeTrace.decisions.some(
        (d) => d.reason === "context-window-exceeded",
      ),
    );
    assert.deepEqual(await ask("overflow".repeat(50000), 400), []);
    assert.deepEqual(
      await ask(large, 400, { model: "local-agent-model-" + models[0].id }),
      [],
    );
    assert.deepEqual(
      await ask("tool turn", 200, {
        system: "s".repeat(30000),
        tools: [{ name: "read", input_schema: { type: "object" } }],
      }),
      ["deepseek-flash"],
    );
    const pin = sid();
    assert.deepEqual(await ask("pinned", 200, {}, pin), ["qwen4"]);
    const history = [
      { role: "user", content: "pinned" },
      {
        role: "assistant",
        content: [{ type: "tool_use", id: "t1", name: "read", input: {} }],
      },
      {
        role: "user",
        content: [{ type: "tool_result", tool_use_id: "t1", content: large }],
      },
    ];
    const readTool = [{ name: "read", input_schema: { type: "object" } }];
    const step = { messages: history, tools: readTool };
    assert.deepEqual(await ask("", 200, step, pin), ["deepseek-flash"]);
    assert.deepEqual(calls[0].messages, history);
    assert.deepEqual(
      await ask("", 409, step, pin),
      [],
      "Completed tool results must not replay",
    );
    const ongoing = [
      ...history,
      {
        role: "assistant",
        content: [
          { type: "tool_use", id: "t2", name: "read", input: { path: "next" } },
        ],
      },
      {
        role: "user",
        content: [
          { type: "tool_result", tool_use_id: "t2", content: "next result" },
        ],
      },
    ];
    assert.deepEqual(
      await ask("", 200, { messages: ongoing, tools: readTool }, pin),
      ["deepseek-flash"],
    );
    assert.deepEqual(calls[0].messages, ongoing);
    assert.deepEqual(await ask("", 409, step, pin), []);
    const unpaired = structuredClone(step);
    unpaired.messages[2].content[0].tool_use_id = "wrong-id";
    const unsafe = sid();
    assert.deepEqual(await ask("pinned", 200, {}, unsafe), ["qwen4"]);
    assert.deepEqual(await ask("", 400, unpaired, unsafe), []);
    const specific = sid();
    const small = "local-agent-model-" + models[0].id;
    assert.deepEqual(await ask("pinned", 200, { model: small }, specific), [
      "qwen4",
    ]);
    assert.deepEqual(
      await ask("", 400, { ...step, model: small }, specific),
      [],
    );
    const repeated = sid();
    assert.deepEqual(await ask("pinned", 200, {}, repeated), ["qwen4"]);
    fault = { model: "deepseek-flash", repeatTool: true };
    assert.deepEqual(await ask("", 409, step, repeated), ["deepseek-flash"]);
    assert.deepEqual(await ask("", 409, step, repeated), []);
    fault = null;
    const medium = structuredClone(step);
    medium.max_tokens = 1024;
    medium.messages[2].content[0].content = "F".repeat(49000);
    const prediction = sid();
    assert.deepEqual(await ask("pinned", 200, {}, prediction), ["qwen4"]);
    assert.deepEqual(await ask("", 200, medium, prediction), [
      "deepseek-flash",
    ]);
    const refusal = sid();
    const shortStep = structuredClone(step);
    shortStep.messages[2].content[0].content = "ok";
    assert.deepEqual(await ask("pinned", 200, {}, refusal), ["qwen4"]);
    fault = { model: "qwen4", status: 400, code: "context_length_exceeded" };
    assert.deepEqual(await ask("", 200, shortStep, refusal), [
      "qwen4",
      "deepseek-flash",
    ]);
    assert.deepEqual(
      calls.map((c) => c.messages),
      [shortStep.messages, shortStep.messages],
    );
    fault = null;
    const outage = sid();
    assert.deepEqual(await ask("pinned", 200, {}, outage), ["qwen4"]);
    fault = { model: "qwen4", status: 503, code: "overloaded_error" };
    assert.deepEqual(await ask("", 200, shortStep, outage), [
      "qwen4",
      "deepseek-flash",
    ]);
    fault = null;
    await awaitCooldown();
    const nextStep = structuredClone(ongoing);
    nextStep[2] = shortStep.messages[2];
    assert.deepEqual(
      await ask("", 200, { messages: nextStep, tools: readTool }, outage),
      ["deepseek-flash"],
    );
    assert.deepEqual(await ask("", 409, shortStep, outage), []);
    assert.deepEqual(
      await ask(
        "",
        200,
        {
          messages: [
            ...history,
            { role: "assistant", content: "OK" },
            { role: "user", content: "next" },
          ],
        },
        pin,
      ),
      ["deepseek-flash"],
    );
    fault = { model: "qwen4", status: 400, code: "context_length_exceeded" };
    assert.deepEqual(await ask("underestimate", 200), [
      "qwen4",
      "deepseek-flash",
    ]);
    assert.deepEqual(
      await ask("no explicit change", 400, {
        model: "local-agent-model-" + models[0].id,
      }),
      ["qwen4"],
    );
    fault.code = "invalid_request";
    assert.deepEqual(await ask("unrelated failure", 400), ["qwen4"]);
    fault = null;
    assert.deepEqual(await ask("no cooldown", 200), ["qwen4"]);
    const h = await fetch(
      hermes.match(/^\s{2}base_url:\s*"([^"]+)"/m)[1] + "/chat/completions",
      {
        method: "POST",
        headers: {
          "Content-Type": "application/json",
          Authorization:
            "Bearer " + hermes.match(/^\s{4}api_key:\s*"([^"]+)"/m)[1],
          "x-hermes-session-id": randomUUID(),
        },
        body: JSON.stringify({
          model: alias,
          messages: [{ role: "user", content: large }],
          max_completion_tokens: 8192,
        }),
      },
    );
    assert.equal(h.status, 200, await h.text());
    assert.equal(calls.at(-1).model, "deepseek-flash");
    const hermesSession = randomUUID();
    const chat = async (messages, expected) => {
      calls.length = 0;
      const reply = await fetch(
        hermes.match(/^\s{2}base_url:\s*"([^"]+)"/m)[1] + "/chat/completions",
        {
          method: "POST",
          headers: {
            "Content-Type": "application/json",
            Authorization:
              "Bearer " + hermes.match(/^\s{4}api_key:\s*"([^"]+)"/m)[1],
            "x-hermes-session-id": hermesSession,
          },
          body: JSON.stringify({
            model: alias,
            messages,
            max_completion_tokens: 8192,
          }),
        },
      );
      assert.equal(reply.status, expected, await reply.text());
      return calls.map((body) => body.model);
    };
    const thread = [{ role: "user", content: "one tool" }];
    assert.deepEqual(await chat(thread, 200), ["qwen4"]);
    thread.push(
      {
        role: "assistant",
        content: null,
        tool_calls: [
          {
            id: "chat-call",
            type: "function",
            function: { name: "read", arguments: "{}" },
          },
        ],
      },
      { role: "tool", tool_call_id: "chat-call", content: large },
    );
    assert.deepEqual(await chat(thread, 200), ["deepseek-flash"]);
    assert.deepEqual(await chat(thread, 409), []);
    console.log(
      "Verified portable sizing, tool forecasts, step migration, deduplication, explicit pins and strict HTTP fallback",
    );
    let revision = published.revision;
    async function update(policy) {
      const next = await api(
        "model-services",
        { ...draft, revision, routingPolicy: policy },
        "PUT",
      );
      revision = next.revision;
    }
    async function negative(policy, status, expected) {
      await update({ ...policy, cooldownSeconds: 1 });
      fault = { model: "qwen4", status, code: "fixture" };
      assert.equal((await verifyMember(models[0])).state, "failed");
      assert.equal(
        (await availability()).state,
        expected,
        JSON.stringify(policy),
      );
      fault = null;
      assert.equal((await verifyMember(models[0])).state, "verified");
    }
    await negative({ enabled: false }, 503, "unavailable");
    await negative(
      { enabled: true, fallbackOnFailure: false },
      503,
      "unavailable",
    );
    await negative(
      { enabled: true, disabledModels: [models[1].id] },
      503,
      "unavailable",
    );
    await negative(
      { enabled: true, fallbackOnRateLimit: false },
      429,
      "unavailable",
    );
    await negative(
      { enabled: true, fallbackOnRateLimit: true },
      429,
      "degraded",
    );
    await negative({ enabled: true }, 503, "degraded");
    console.log(
      "Applied route policy to member verification, including failure and rate-limit opt-outs",
    );
    await update({ enabled: true, disabledModels: [models[1].id] });
    assert.deepEqual(await ask(large, 400), []);
    await update({ enabled: false });
    assert.deepEqual(await ask(large, 400), []);
    await update({ enabled: true, fallbackOnFailure: false });
    fault = { model: "qwen4", status: 400, code: "context_length_exceeded" };
    assert.deepEqual(await ask("no failure fallback", 400), ["qwen4"]);
    fault = null;
    // No verification or cooldown marker. The first refused connection is
    // a local decision, including when the policy forbids switching.
    await stop(server);
    const denied = sid();
    assert.deepEqual(await ask("stay local", 503, {}, denied), []);
    const refused = await traceFor(denied);
    assert.equal(refused.request.attempts.length, 0);
    assert.equal(
      refused.routeTrace.decisions[0].reason,
      "local-connection-refused",
    );
    await listen(server, port);
    assert.deepEqual(await ask("stay local", 200, {}, denied), ["qwen4"]);
    await update({ enabled: true, maxAttempts: 1 });
    await stop(server);
    const cold = sid();
    assert.deepEqual(await ask("offline on first use", 200, {}, cold), [
      "deepseek-flash",
    ]);
    const fast = await traceFor(cold);
    assert.equal(fast.request.attempts.length, 1);
    const winner = fast.request.attempts[0].routing.service;
    assert.equal(winner.attempt, 1);
    assert.equal(winner.fallbackReason, "local_connection_refused");
    assert.equal(
      fast.routeTrace.decisions[0].reason,
      "local-connection-refused",
    );
    assert.deepEqual(
      await ask("explicit offline primary", 503, {
        model: "local-agent-model-" + models[0].id,
      }),
      [],
    );
    await listen(server, port);
    assert.deepEqual(await ask("recovered", 200), ["qwen4"]);
    assert.equal((await availability()).state, "healthy");
    console.log(
      "Cold loopback fallback used one send, respected opt-out and explicit models, and recovered on the next request",
    );
    assert.deepEqual(await ask(large, 200), ["deepseek-flash"]);
    await update(draft.routingPolicy);
    console.log(
      "Verified disabled models, policy off, failure opt-out, single-attempt routing and skip evidence",
    );
    fault = { model: "deepseek-flash", status: 429, code: "rate_limit_error" };
    assert.deepEqual(await ask(large, 429), ["deepseek-flash"]);
    assert.deepEqual(Object.keys(files).map(read), baseline);
    assert.equal(
      (await api("model-services")).services[0].defaultModelId,
      models[0].id,
    );
    console.log(
      "Large-model rate limit never sent to undersized fallback. Settings and default preference unchanged.",
    );
  }
} finally {
  if (service?.exitCode === null) {
    service.kill("SIGTERM");
    await once(service, "exit");
  }
  await stop(server);
  await stop(backup);
  if (cli) console.log(JSON.stringify(cleanFixtureKeychain(data)));
  rmSync(root, { recursive: true, force: true });
}
